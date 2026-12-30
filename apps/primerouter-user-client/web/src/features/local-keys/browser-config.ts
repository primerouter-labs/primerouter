import configUrl from "../../gen/agent-config.wasm?url";
import { requestJson } from "../../shared/api/http";
import { BROWSER_CONFIG_ERROR_CODE } from "../../shared/constants/domain";

type Renderer = {
  memory: WebAssembly.Memory;
  allocate(length: number): number;
  generate_config(): number;
  result_ptr(): number;
};
type Model = { id: string; name: string };
type Source = { apiKeyId: string; models: Model[] };
export class KeyChanged extends Error {}
export class ConfigError extends Error {}

export async function agentModels(id: string) {
  const source = await requestJson<Source>("/_primerouter/client/agent-models");
  if (source.apiKeyId !== id) throw new KeyChanged();
  return source.models;
}

export const catalogFilename = "primerouter-model-catalog.json";

export async function render<T extends object | null>(request: object): Promise<T> {
  const response = await fetch(configUrl);
  let wasm: Renderer;
  const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), {
    env: {
      random_uuid: (ptr: number) => {
        crypto.getRandomValues(new Uint8Array(wasm.memory.buffer, ptr, 16));
      },
      unix_millis: Date.now,
    },
  });
  wasm = instance.exports as unknown as Renderer;
  const bytes = new TextEncoder().encode(JSON.stringify(request));
  const offset = wasm.allocate(bytes.length);
  new Uint8Array(wasm.memory.buffer, offset, bytes.length).set(bytes);
  const size = wasm.generate_config();
  const result: T | { error: string } | { failure: unknown } = JSON.parse(
    new TextDecoder().decode(new Uint8Array(wasm.memory.buffer, wasm.result_ptr(), size)),
  );
  if (result && "failure" in result) throw result.failure;
  if (result && "error" in result) throw new ConfigError(result.error);
  return result;
}

export async function codexCatalog(id: string) {
  const data = await requestJson<{ apiKeyId: string; catalog: { models: unknown[] } }>(
    "/_primerouter/client/codex-catalog",
  );
  if (data.apiKeyId !== id) throw new KeyChanged();
  if (!data.catalog.models.length) throw new ConfigError(BROWSER_CONFIG_ERROR_CODE.NO_CODEX_MODELS);
  return JSON.stringify(data.catalog, null, 2) + "\n";
}
