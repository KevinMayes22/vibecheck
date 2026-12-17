import type { DeviceInfoDto, FileStateDto, FileStatusDto, ModelStatusDto, ModelsOverviewDto } from "./bindings";

/** A four-file model like the manifest's; `states` sets each file's state in order. */
export function model(states: [FileStateDto, FileStateDto, FileStateDto, FileStateDto] = ["missing", "missing", "missing", "missing"]): ModelStatusDto {
  const spec = [
    { role: "audio_encoder", path: "audio_model.onnx", size: 117_600_000 },
    { role: "text_encoder", path: "text_model.onnx", size: 498_200_000 },
    { role: "tokenizer", path: "tokenizer.json", size: 2_100_000 },
    { role: "preprocessor_config", path: "preprocessor_config.json", size: 1_000 },
  ] as const;
  const files: FileStatusDto[] = spec.map((f, i) => ({ ...f, state: states[i] ?? "missing", partial_bytes: 0 }));
  const worst = (["corrupt", "missing", "downloading", "verifying", "ready"] as const).find((s) => states.includes(s)) ?? "ready";
  return {
    id: "clap",
    display_name: "CLAP audio-text model",
    revision: "r1",
    total_size: files.reduce((a, f) => a + f.size, 0),
    bytes_to_download: files.filter((f) => f.state === "missing" || f.state === "corrupt").reduce((a, f) => a + f.size, 0),
    state: worst,
    files,
  };
}

export function overview(m: ModelStatusDto, tokenSet = false): ModelsOverviewDto {
  return { default_model_id: m.id, models_dir: "C:/Users/me/AppData/Local/VibeCheck/models", token_set: tokenSet, models: [m] };
}

export const device: DeviceInfoDto = {
  preference: "auto",
  active: { device: "direct_ml", label: "DirectML (GPU)" },
  available: ["NVIDIA GeForce RTX 5070 Laptop GPU"],
};

export const engine = {
  phase: "no_model" as const,
  stage: null,
  message: null,
  model_id: "clap",
  device: null,
  indexed_audio: 0,
  indexed_windows: 0,
};
