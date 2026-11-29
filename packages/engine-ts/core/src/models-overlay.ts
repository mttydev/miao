import type { ModelsCatalog } from "./models-catalog"

export * as ModelsOverlay from "./models-overlay"

/**
 * Catalog entries miao maintains itself, merged over the fetched the catalog
 * snapshot (and over any `MIAO_MODELS_PATH`). This is the fallback for
 * providers that the catalog does not list yet, so a provider can ship without
 * waiting on an upstream catalog change.
 *
 * `commandcode` is backed by the CLI subscription endpoint rather than the
 * documented Provider API, so it has no `npm` and stays `native`: the V2
 * session runner routes it through `CommandCode.route`. Its model list is
 * discovered at runtime (see `plugin/provider/commandcode.ts`); only the
 * provider identity and credential environment names live here.
 */
export const providers: Record<string, ProviderPatch> = {
  commandcode: {
    id: "commandcode",
    name: "Command Code",
    env: ["CMD_API_KEY", "COMMAND_CODE_API_KEY"],
    api: "https://api.commandcode.ai",
    models: {},
  },
  /**
   * TokenGP is an OpenAI-compatible reseller for DeepSeek, Alibaba, Moonshot,
   * and Zhipu models. It does not appear in the upstream catalog yet, so the
   * provider identity, endpoint, and static model list live here. The model
   * ids and capabilities mirror the catalog's canonical entries for the same
   * models; prices are TokenGP's CNY list (tokengp.com/models) converted at
   * 6.7 CNY/USD, the rate the catalog's Chinese-provider costs already imply,
   * because every cost field is USD per million tokens.
   */
  tokengp: {
    id: "tokengp",
    name: "TokenGP",
    env: ["TOKENGP_API_KEY"],
    api: "https://api.tokengp.com/v1",
    npm: "@ai-sdk/openai-compatible",
    models: {
      "deepseek-v4.1-flash": {
        name: "DeepSeek V4.1 Flash 1017",
        family: "deepseek-flash",
        release_date: "2026-10-17",
        attachment: true,
        reasoning: true,
        reasoning_options: [
          { type: "toggle" },
          { type: "effort", values: ["low", "high", "max"] },
        ],
        tool_call: true,
        interleaved: { field: "reasoning_content" },
        temperature: true,
        modalities: { input: ["text", "image"], output: ["text"] },
        limit: { context: 1000000, output: 384000 },
        cost: { input: 0.10746, output: 0.42985, cache_read: 0.00215 },
      },
      "qwen3.8-max": {
        name: "Qwen3.8 Max",
        family: "qwen-max",
        release_date: "2026-08-03",
        attachment: true,
        reasoning: true,
        reasoning_options: [
          { type: "toggle" },
          { type: "effort", values: ["low", "medium", "xhigh"] },
          { type: "budget_tokens", min: 0, max: 262144 },
        ],
        tool_call: true,
        interleaved: { field: "reasoning_content" },
        temperature: true,
        modalities: { input: ["text", "image", "video", "pdf"], output: ["text"] },
        limit: { context: 1000000, output: 131072 },
        cost: { input: 1.00299, output: 3.00896 },
      },
      "kimi-k3": {
        name: "Kimi K3",
        family: "kimi",
        release_date: "2026-07-16",
        attachment: true,
        reasoning: true,
        reasoning_options: [{ type: "effort", values: ["low", "high", "max"] }],
        tool_call: true,
        interleaved: { field: "reasoning_content" },
        temperature: false,
        modalities: { input: ["text", "image", "video"], output: ["text"] },
        limit: { context: 1048576, output: 1048576 },
        cost: { input: 1.67164, output: 8.35821 },
      },
      "glm-5.3-flash": {
        name: "GLM-5.3-Flash",
        family: "glm-flash",
        release_date: "2026-08-26",
        attachment: true,
        reasoning: true,
        reasoning_options: [{ type: "effort", values: ["low", "high", "max"] }],
        tool_call: true,
        interleaved: { field: "reasoning_content" },
        temperature: true,
        modalities: { input: ["text", "image", "video", "pdf"], output: ["text"] },
        limit: { context: 1000000, output: 131072 },
        cost: { input: 0.06687, output: 0.23403 },
      },
      "glm-5.3": {
        name: "GLM-5.3",
        family: "glm",
        release_date: "2026-08-14",
        attachment: false,
        reasoning: true,
        reasoning_options: [{ type: "effort", values: ["low", "high", "max"] }],
        tool_call: true,
        interleaved: { field: "reasoning_content" },
        temperature: true,
        modalities: { input: ["text"], output: ["text"] },
        limit: { context: 1000000, output: 131072 },
        cost: { input: 0.48955, output: 1.71343 },
      },
    },
  },
  /**
   * The coding-plan gateway bills through subscription quota, and the upstream
   * catalog records that as zero cost on every model. Zero is the marginal
   * price, not the value of the tokens, so usage display and native-engine
   * pricing both read $0.00 and comparisons like the engine cost benchmark
   * lose their cost column. Patch the two models the plan officially supports
   * (per bigmodel.cn/glm-coding) with their standard-API reference rates,
   * mirrored from this catalog's own `zhipuai` entries so both providers stay
   * consistent (source: https://open.bigmodel.cn/pricing).
   */
  "zhipuai-coding-plan": {
    id: "zhipuai-coding-plan",
    models: {
      "glm-5.3": {
        cost: { input: 1.19516, output: 4.18306, cache_read: 0.29879, cache_write: 0 },
      },
      "glm-5.3-flash": {
        cost: { input: 0.11952, output: 0.41831, cache_read: 0.03436, cache_write: 0 },
      },
    },
  },
  /**
   * Volcengine (Ark) serves this DeepSeek V4.1 Flash build with image input,
   * but the catalog marks the dated id text-only. Ark accepts an `image_url`
   * part for it and describes the picture (checked against the live
   * endpoint), so restore the modality; otherwise the engine replaces a
   * pasted image with the "model does not support image input" marker.
   */
  volcengine: {
    id: "volcengine",
    models: {
      "deepseek-v4-1-flash-261017": {
        modalities: { input: ["text", "image"], output: ["text"] },
      },
    },
  },
}

/**
 * Overlay providers may carry partial model patches (for example a cost-only
 * correction), so overlay models merge field-wise over the catalog entry
 * instead of replacing it.
 */
type ModelPatch = Partial<Omit<ModelsCatalog.Model, "id">>
type ProviderPatch = Partial<Omit<ModelsCatalog.Provider, "id" | "models">> & {
  id: ModelsCatalog.Provider["id"]
  models: Record<string, ModelPatch>
}

/** Merge the overlay over a catalog, letting overlay provider fields win. */
export const merge = (catalog: Record<string, ModelsCatalog.Provider>): Record<string, ModelsCatalog.Provider> => {
  const result = { ...catalog }
  for (const [id, provider] of Object.entries(providers)) {
    const existing = result[id]
    result[id] = {
      ...existing,
      ...provider,
      models: {
        ...existing?.models,
        ...Object.fromEntries(
          Object.entries(provider.models).map(([modelID, model]) => [
            modelID,
            { ...existing?.models[modelID], ...model },
          ]),
        ),
      },
    }
  }
  return result
}
