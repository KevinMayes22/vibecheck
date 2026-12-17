import { Cpu } from "lucide-react";
import type { DeviceInfoDto, DeviceSetting } from "../bindings";

export const DEVICE_LABELS: Record<DeviceSetting, string> = {
  auto: "Automatic",
  direct_ml: "DirectML (GPU)",
  cpu: "CPU",
};

/** Where inference runs (or will run), straight from `device_get`. */
export function DeviceBadge({ device }: { device: DeviceInfoDto | null }) {
  if (!device) return null;
  const fellBack = device.active?.fallback_reason != null;
  const text = device.active
    ? `Running on ${device.active.label}${fellBack ? " (DirectML unavailable)" : ""}`
    : `Device: ${DEVICE_LABELS[device.preference]}`;
  return (
    <span
      className={`flex items-center gap-2 whitespace-nowrap text-meta ${fellBack ? "text-leader-amber" : "text-bone-500"}`}
      data-testid="device-badge"
      title={device.active?.fallback_reason ?? device.available.join(" | ")}
    >
      <Cpu aria-hidden size={14} strokeWidth={1.75} />
      {text}
    </span>
  );
}
