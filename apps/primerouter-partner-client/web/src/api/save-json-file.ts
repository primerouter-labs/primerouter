import { invoke, isTauri } from "@tauri-apps/api/core";

export async function saveJsonFile(fileName: string, data: unknown): Promise<boolean> {
  const content = JSON.stringify(data, null, 2);
  if (isTauri()) {
    return invoke<boolean>("desktop_save_json_export", { fileName, content });
  }
  const url = URL.createObjectURL(new Blob([content], { type: "application/json" }));
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = fileName;
  document.body.appendChild(anchor);
  anchor.click();
  anchor.remove();
  URL.revokeObjectURL(url);
  return true;
}
