import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import {
  Button,
  Dialog,
  ErrorBox,
  Field,
  Input,
  Select,
  toast,
} from "@/components/ui";
import { useGroups } from "@/hooks/queries";
import { api } from "@/lib/api";
import type { Device } from "@/lib/types";
import { t } from "@/lib/i18n";

/** Create (device undefined) or edit a device. Passwords are write-only: blank = keep current. */
export function DeviceForm({
  open,
  onClose,
  device,
  initial,
}: {
  open: boolean;
  onClose: () => void;
  device?: Device;
  /** Prefill for a new device (e.g. from network discovery). */
  initial?: {
    name?: string;
    host?: string;
    tls?: boolean;
    wsman_port?: number;
  };
}) {
  const qc = useQueryClient();
  const groups = useGroups();
  const [f, setF] = useState(() => ({
    name: device?.name ?? initial?.name ?? "",
    host: device?.host ?? initial?.host ?? "",
    username: device?.username ?? "admin",
    password: "",
    rfb_password: "",
    wsman_port: device?.wsman_port ?? initial?.wsman_port ?? 16992,
    redirection_port:
      device?.redirection_port ?? (initial?.tls ? 16995 : 16994),
    tls: device?.tls ?? initial?.tls ?? false,
    kvm_transport: device?.kvm_transport ?? "intel",
    keyboard_layout: device?.keyboard_layout ?? "physical",
    notes: device?.notes ?? "",
    wol_mac: device?.settings?.wol_mac ?? "",
    tags: device?.tags.join(", ") ?? "",
    group_ids: device?.groups.map((g) => g.id) ?? ([] as string[]),
  }));
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const up = <K extends keyof typeof f>(k: K, v: (typeof f)[K]) =>
    setF((s) => ({ ...s, [k]: v }));

  const save = async () => {
    setBusy(true);
    setError(null);
    const body: Record<string, unknown> = {
      ...f,
      tags: f.tags
        .split(",")
        .map((x) => x.trim())
        .filter(Boolean),
      wsman_port: Number(f.wsman_port),
      redirection_port: Number(f.redirection_port),
    };
    if (!f.password) delete body.password;
    if (!f.rfb_password) delete body.rfb_password;
    try {
      if (device) await api.patch(`/devices/${device.id}`, body);
      else await api.post("/devices", body);
      toast.ok(device ? t("Equipo actualizado") : t("Equipo añadido"));
      qc.invalidateQueries();
      onClose();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      onClose={onClose}
      wide
      title={
        device ? t("Editar {name}", { name: device.name }) : t("Añadir equipo")
      }
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("Cancelar")}
          </Button>
          <Button variant="primary" loading={busy} onClick={save}>
            {t("Guardar")}
          </Button>
        </>
      }
    >
      <div className="grid grid-cols-2 gap-3">
        <Field label={t("Nombre")}>
          <Input
            value={f.name}
            onChange={(e) => up("name", e.target.value)}
            placeholder="PC-Aula-01"
          />
        </Field>
        <Field
          label={t("Host / IP")}
          hint={t(
            "Debe estar dentro de las redes permitidas (AMT_ALLOWED_CIDRS).",
          )}
        >
          <Input
            value={f.host}
            onChange={(e) => up("host", e.target.value)}
            placeholder="192.168.1.105"
          />
        </Field>
        <Field label={t("Usuario AMT")}>
          <Input
            value={f.username}
            onChange={(e) => up("username", e.target.value)}
          />
        </Field>
        <Field
          label={t("Contraseña AMT")}
          hint={
            device
              ? t("Vacío = mantener la actual.")
              : t("Se guarda cifrada (AES-256-GCM).")
          }
        >
          <Input
            type="password"
            autoComplete="new-password"
            value={f.password}
            onChange={(e) => up("password", e.target.value)}
          />
        </Field>
        <Field label={t("Puerto WS-Man")}>
          <Input
            type="number"
            value={f.wsman_port}
            onChange={(e) => up("wsman_port", Number(e.target.value))}
          />
        </Field>
        <Field label={t("Puerto redirección")}>
          <Input
            type="number"
            value={f.redirection_port}
            onChange={(e) => up("redirection_port", Number(e.target.value))}
          />
        </Field>
        <Field label={t("Transporte KVM")}>
          <Select
            className="w-full"
            value={f.kvm_transport}
            onChange={(e) =>
              up("kvm_transport", e.target.value as Device["kvm_transport"])
            }
          >
            <option value="intel">
              {t("Redirección Intel (16994/16995)")}
            </option>
            <option value="rfb">{t("RFB estándar (5900)")}</option>
          </Select>
        </Field>
        <Field label={t("Teclado remoto")}>
          <Select
            className="w-full"
            value={f.keyboard_layout}
            onChange={(e) =>
              up("keyboard_layout", e.target.value as Device["keyboard_layout"])
            }
          >
            <option value="physical">{t("Físico (scancodes)")}</option>
            <option value="es">{t("Español")}</option>
            <option value="us">{t("Inglés (EE. UU.)")}</option>
          </Select>
        </Field>
        {f.kvm_transport === "rfb" && (
          <Field
            label={t("Contraseña RFB (puerto 5900)")}
            hint={t("Vacío = mantener la actual.")}
          >
            <Input
              type="password"
              autoComplete="new-password"
              value={f.rfb_password}
              onChange={(e) => up("rfb_password", e.target.value)}
            />
          </Field>
        )}
        <Field
          label={t("MAC para Wake-on-LAN")}
          hint={t("Vacío = usar la del inventario de AMT.")}
        >
          <Input
            value={f.wol_mac}
            onChange={(e) => up("wol_mac", e.target.value)}
            placeholder="aa:bb:cc:dd:ee:ff"
            className="font-mono"
          />
        </Field>
        <Field label={t("Etiquetas")} hint={t("Separadas por comas.")}>
          <Input
            value={f.tags}
            onChange={(e) => up("tags", e.target.value)}
            placeholder="aula, planta-1"
          />
        </Field>
        <label className="col-span-2 flex items-center gap-2 text-sm">
          <input
            type="checkbox"
            checked={f.tls}
            onChange={(e) => {
              const tls = e.target.checked;
              // Move ports that are still on the other mode's defaults; custom ports stay.
              setF((s) => ({
                ...s,
                tls,
                wsman_port:
                  Number(s.wsman_port) === (tls ? 16992 : 16993)
                    ? tls
                      ? 16993
                      : 16992
                    : s.wsman_port,
                redirection_port:
                  Number(s.redirection_port) === (tls ? 16994 : 16995)
                    ? tls
                      ? 16995
                      : 16994
                    : s.redirection_port,
              }));
            }}
          />
          {t("Usar TLS (puertos 16993/16995)")}
        </label>
        {!!groups.data?.length && (
          <div className="col-span-2">
            <span className="text-xs font-medium text-muted">
              {t("Grupos")}
            </span>
            <div className="mt-1 flex flex-wrap gap-3">
              {groups.data.map((g) => (
                <label key={g.id} className="flex items-center gap-1.5 text-sm">
                  <input
                    type="checkbox"
                    checked={f.group_ids.includes(g.id)}
                    onChange={(e) =>
                      up(
                        "group_ids",
                        e.target.checked
                          ? [...f.group_ids, g.id]
                          : f.group_ids.filter((x) => x !== g.id),
                      )
                    }
                  />
                  {g.name}
                </label>
              ))}
            </div>
          </div>
        )}
        <div className="col-span-2">
          <Field label={t("Notas")}>
            <textarea
              value={f.notes}
              onChange={(e) => up("notes", e.target.value)}
              className="min-h-16 w-full rounded-md border border-line bg-bg p-2 text-sm focus:border-accent focus:outline-none"
            />
          </Field>
        </div>
      </div>
      <div className="mt-3">
        <ErrorBox error={error} />
      </div>
    </Dialog>
  );
}
