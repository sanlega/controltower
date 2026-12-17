//! MCP server (Streamable HTTP, stateless JSON responses) at POST /mcp, so AI agents can
//! manage the machines. Auth = an API token (`Authorization: Bearer amtc_…`). Every tool is
//! one call to the REST API with that same token, so roles, NetPolicy, `confirm` checks and
//! the audit log apply exactly as for any other client.

use axum::Json;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use tower::ServiceExt;

use crate::app::AppState;

const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_TEXT: usize = 100_000;

/// (name, description, method, path with {placeholders} taken from the arguments, input schema).
/// Arguments not used in the path become the JSON body of POST calls.
fn tools() -> Vec<(&'static str, &'static str, Method, &'static str, Value)> {
    let dev = json!({"type": "string", "description": "id del equipo (de list_devices)"});
    let confirm = json!({"type": "boolean", "description": "true solo si el usuario ha confirmado la acción"});
    let id_only =
        json!({"type": "object", "properties": {"device_id": dev}, "required": ["device_id"]});
    let none = json!({"type": "object", "properties": {}});
    vec![
        (
            "list_devices",
            "Lista los equipos AMT con su estado de energía y conectividad.",
            Method::GET,
            "/devices",
            none.clone(),
        ),
        (
            "device_status",
            "Estado actual de un equipo (energía, AMT accesible).",
            Method::GET,
            "/devices/{device_id}/status",
            id_only.clone(),
        ),
        (
            "device_inventory",
            "Inventario de hardware de un equipo (CPU, RAM, discos, BIOS).",
            Method::GET,
            "/devices/{device_id}/inventory",
            id_only.clone(),
        ),
        (
            "device_events",
            "Registro de eventos AMT de un equipo.",
            Method::GET,
            "/devices/{device_id}/events",
            id_only.clone(),
        ),
        (
            "power",
            "Cambia la energía de un equipo. off, reset, power_cycle y graceful_* necesitan confirm=true.",
            Method::POST,
            "/devices/{device_id}/power",
            json!({"type": "object", "properties": {
                "device_id": dev,
                "action": {"type": "string", "enum": ["on", "off", "reset", "power_cycle", "graceful_off", "graceful_reset"]},
                "confirm": confirm,
            }, "required": ["device_id", "action"]}),
        ),
        (
            "boot",
            "Fija el siguiente arranque (BIOS, PXE, disco…) y, con apply_power (por defecto), reinicia o enciende el equipo. Necesita confirm=true si el equipo está encendido.",
            Method::POST,
            "/devices/{device_id}/boot",
            json!({"type": "object", "properties": {
                "device_id": dev,
                "target": {"type": "string", "enum": ["normal", "bios", "pxe", "hard_drive", "optical", "virtual_media", "virtual_floppy"]},
                "apply_power": {"type": "boolean"},
                "confirm": confirm,
            }, "required": ["device_id", "target"]}),
        ),
        (
            "wake_on_lan",
            "Envía un paquete Wake-on-LAN al equipo.",
            Method::POST,
            "/devices/{device_id}/wol",
            id_only.clone(),
        ),
        (
            "list_images",
            "Imágenes ISO/IMG subidas, para montar por USB-R o servir por PXE.",
            Method::GET,
            "/images",
            none.clone(),
        ),
        (
            "mount_image",
            "Monta una imagen como CD virtual (USB-R). Con boot=true arranca desde ella (necesita confirm=true).",
            Method::POST,
            "/devices/{device_id}/media/mount",
            json!({"type": "object", "properties": {
                "device_id": dev,
                "image_id": {"type": "string"},
                "boot": {"type": "boolean"},
                "confirm": confirm,
            }, "required": ["device_id", "image_id"]}),
        ),
        (
            "unmount_image",
            "Desmonta la imagen virtual del equipo.",
            Method::POST,
            "/devices/{device_id}/media/unmount",
            id_only,
        ),
        (
            "pxe_status",
            "Estado del arranque en red (PXE): ajustes, servicio y asignaciones.",
            Method::GET,
            "/pxe",
            none.clone(),
        ),
        (
            "pxe_assign",
            "Asigna una imagen para arrancar por red. Con boot_now=true reinicia los equipos AMT por PXE ya.",
            Method::POST,
            "/pxe/assignments",
            json!({"type": "object", "properties": {
                "image_id": {"type": "string"},
                "device_ids": {"type": "array", "items": {"type": "string"}},
                "macs": {"type": "array", "items": {"type": "string"}},
                "once": {"type": "boolean", "description": "solo el siguiente arranque (por defecto true)"},
                "boot_now": {"type": "boolean"},
            }, "required": ["image_id"]}),
        ),
        (
            "pxe_log",
            "Últimos eventos del arranque en red (DHCP, TFTP, HTTP, NBD).",
            Method::GET,
            "/pxe/log",
            none,
        ),
        (
            "api",
            "Cualquier otra llamada a la API REST de AMT Control (/api/v1). Ejemplos: GET /overview, GET /audit, POST /bulk/power.",
            Method::POST,
            "",
            json!({"type": "object", "properties": {
                "method": {"type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]},
                "path": {"type": "string", "description": "ruta relativa a /api/v1, p. ej. /overview"},
                "body": {"type": "object"},
            }, "required": ["method", "path"]}),
        ),
    ]
}

/// POST /mcp — one JSON-RPC message per request.
pub async fn handle(
    State(st): State<AppState>,
    headers: HeaderMap,
    Json(msg): Json<Value>,
) -> Response {
    let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.starts_with("Bearer "))
        .map(str::to_string)
    else {
        return unauthorized();
    };
    if crate::auth::tokens::authenticate(&st, auth[7..].trim(), &Method::GET, "/mcp")
        .await
        .is_err()
    {
        return unauthorized();
    }
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or_default();
    let Some(id) = id else {
        return StatusCode::ACCEPTED.into_response(); // notification (e.g. notifications/initialized)
    };
    let p = &msg["params"];
    let result = match method {
        "initialize" => {
            let asked = p["protocolVersion"].as_str().unwrap_or_default();
            let v = VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&VERSIONS[0]);
            Ok(json!({
                "protocolVersion": v,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "amt-control", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Gestiona equipos Intel AMT: energía, arranque, imágenes y PXE. Empieza por list_devices. Las acciones destructivas necesitan confirm=true: pídele confirmación al usuario antes.",
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(
            json!({"tools": tools().into_iter().map(|(name, desc, m, _, schema)| json!({
            "name": name,
            "description": desc,
            "inputSchema": schema,
            "annotations": {"readOnlyHint": m == Method::GET, "destructiveHint": m != Method::GET},
        })).collect::<Vec<_>>()}),
        ),
        "tools/call" => {
            call(
                &st,
                &auth,
                p["name"].as_str().unwrap_or_default(),
                &p["arguments"],
            )
            .await
        }
        _ => Err((-32601, format!("método no soportado: {method}"))),
    };
    Json(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, m)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": m}})
        }
    })
    .into_response()
}

fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        [(header::WWW_AUTHENTICATE, "Bearer")],
        "usa un token de API: Authorization: Bearer amtc_…",
    )
        .into_response()
}

/// The REST request a tool call maps to: (method, path under /api/v1, body).
fn request_for(name: &str, args: &Value) -> Result<(Method, String, Option<Value>), String> {
    let mut args = args.as_object().cloned().unwrap_or_default();
    if name == "api" {
        let m = args
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let m = Method::from_bytes(m.to_uppercase().as_bytes())
            .map_err(|_| "method inválido".to_string())?;
        let path = args.get("path").and_then(Value::as_str).unwrap_or_default();
        if !path.starts_with('/') || path.contains("..") {
            return Err("path debe empezar por / (relativo a /api/v1)".into());
        }
        return Ok((m, path.to_string(), args.get("body").cloned()));
    }
    let (_, _, m, tpl, _) = tools()
        .into_iter()
        .find(|t| t.0 == name)
        .ok_or_else(|| format!("herramienta desconocida: {name}"))?;
    let mut path = tpl.to_string();
    while let Some(a) = path.find('{') {
        let b = path[a..].find('}').map(|b| a + b).ok_or("plantilla rota")?;
        let key = path[a + 1..b].to_string();
        let v = args
            .remove(&key)
            .and_then(|v| v.as_str().map(str::to_string))
            .filter(|v| !v.is_empty() && !v.contains(['/', '?', '#']))
            .ok_or_else(|| format!("falta {key}"))?;
        path.replace_range(a..=b, &v);
    }
    let body = (m == Method::POST).then_some(Value::Object(args));
    Ok((m, path, body))
}

async fn call(st: &AppState, auth: &str, name: &str, args: &Value) -> Result<Value, (i64, String)> {
    let (m, path, body) = request_for(name, args).map_err(|e| (-32602, e))?;
    let mut rq = Request::builder()
        .method(m)
        .uri(format!("/api/v1{path}"))
        .header(header::AUTHORIZATION, auth);
    if body.is_some() {
        rq = rq.header(header::CONTENT_TYPE, "application/json");
    }
    let rq = rq
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .map_err(|e| (-32602, e.to_string()))?;
    let app = axum::Router::new()
        .nest("/api/v1", crate::api::routes())
        .with_state(st.clone());
    let res = app.oneshot(rq).await.map_err(|e| (-32603, e.to_string()))?;
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 8 << 20)
        .await
        .map_err(|e| (-32603, e.to_string()))?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if text.len() > MAX_TEXT {
        let mut cut = MAX_TEXT;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text += "\n…(recortado)";
    }
    if text.is_empty() {
        text = status.to_string();
    }
    Ok(json!({
        "content": [{"type": "text", "text": text}],
        "isError": !status.is_success(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_tools_to_rest_calls() {
        let (m, p, b) = request_for(
            "power",
            &json!({"device_id": "d1", "action": "off", "confirm": true}),
        )
        .unwrap();
        assert_eq!((m, p.as_str()), (Method::POST, "/devices/d1/power"));
        assert_eq!(b.unwrap(), json!({"action": "off", "confirm": true}));
        let (m, p, b) = request_for("device_status", &json!({"device_id": "d1"})).unwrap();
        assert_eq!(
            (m, p.as_str(), b),
            (Method::GET, "/devices/d1/status", None)
        );
        assert!(request_for("power", &json!({"device_id": "../users"})).is_err());
        assert!(request_for("power", &json!({})).is_err());
        assert!(request_for("api", &json!({"method": "GET", "path": "overview"})).is_err());
        let (m, p, _) = request_for("api", &json!({"method": "get", "path": "/overview"})).unwrap();
        assert_eq!((m, p.as_str()), (Method::GET, "/overview"));
    }
}
