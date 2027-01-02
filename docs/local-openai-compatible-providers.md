# Local OpenAI-compatible providers and skills setup

This guide covers two common offline/local workflows:

1. running Claw against an OpenAI-compatible local model server such as Ollama, LM Studio, llama.cpp, or vLLM; and
2. installing local skills from disk so Claw can discover them without network access.

## Claw is not Claude-only

Claw Code is a Claude-Code-shaped workflow/runtime, not a Claude-only product. It supports Anthropic directly and can target OpenAI-compatible, provider-routed, and local models depending on configuration. Non-Claude providers are supported honestly: they may require stricter tool-call and response-shape compatibility, and some slash/tool workflows can be rougher than first-party Anthropic/OpenAI paths. Provider-specific identity leaks are bugs, not intended product positioning.

If you need the most polished daily-driver experience for a specific non-Claude model today, compare that provider’s native tools. If you need runtime/provider hackability, Claw’s OpenAI-compatible route is the intended extension path.

## OpenAI-compatible routing basics

Set `OPENAI_BASE_URL` to the server’s `/v1` endpoint and set `OPENAI_API_KEY` to either the required token or a harmless placeholder for local servers that expect an Authorization header. Authless local/private OpenAI-compatible servers can leave `OPENAI_API_KEY` unset. The model name must match what the server exposes.

```bash
export OPENAI_BASE_URL="http://127.0.0.1:11434/v1"
export OPENAI_API_KEY="local-dev-token"
claw --model "qwen3:latest" prompt "Reply exactly HELLO_WORLD_123"
```

Routing notes:

- Use the `openai/` prefix for OpenAI-compatible gateways when you need prefix routing to win over ambient Anthropic credentials, for example `--model "openai/gpt-4.1-mini"` with OpenRouter.
- For local servers, prefer the exact model ID reported by the server (`qwen3:latest`, `llama3.2`, etc.). If your local gateway exposes slash-containing IDs, prefix the exact slug with `local/` so Claw routes through OpenAI-compatible transport while sending the rest verbatim, for example `--model "local/Qwen/Qwen2.5-Coder-7B-Instruct"`.
- When `OPENAI_BASE_URL` points at a loopback or private-network address (`localhost`, `127.0.0.1`, `10.x`, `192.168.x`, `172.16-31.x`), Claw accepts **any** non-empty model name — bare aliases like `mistral` work with no dot, colon, or slash required. This covers LM Studio and llama.cpp server setups that register models under a plain `--alias`, not just Ollama-style tagged names (`llama3.2`, `qwen2.5-coder:7b`). `local/` is still needed only to preserve slash-containing IDs verbatim (e.g. Hugging Face repo IDs for vLLM/mlx-lm).
- Against a remote/hosted OpenAI-compatible gateway (not local/private), Claw keeps the stricter `provider/model` or dot/colon-tag requirement so a mistyped bare name doesn't silently route to a paid hosted API.
- Tool workflows need model/server support for OpenAI-compatible tool calls. Plain prompt smoke tests can pass even when slash/tool workflows still fail because the server returns an incompatible tool-call shape.

## Raw `/v1/chat/completions` smoke test

Before debugging Claw, verify the local server speaks the expected wire format:

```bash
curl -sS "$OPENAI_BASE_URL/chat/completions" \
  -H "Authorization: Bearer ${OPENAI_API_KEY:-local-dev-token}" \
  -H "Content-Type: application/json" \
  -d '{
    "model": "qwen3:latest",
    "messages": [{"role": "user", "content": "Reply exactly HELLO_WORLD_123"}],
    "stream": false
  }'
```

Expected result: a JSON response with one assistant message containing `HELLO_WORLD_123`. If this fails, fix the local server, model name, or auth token before changing Claw settings.

## Ollama

Start Ollama and pull a model:

```bash
ollama pull qwen3:latest
ollama serve
```

In another shell:

```bash
export OLLAMA_HOST="http://127.0.0.1:11434"
claw --model "qwen3:latest" prompt "Reply exactly HELLO_WORLD_123"
```

`OLLAMA_HOST` is the preferred env var for Ollama. Claw routes all models to the local OpenAI-compatible endpoint automatically when this is set, and no API key is needed. The older `OPENAI_BASE_URL` + `OPENAI_API_KEY` workaround is also supported for existing setups.

If Ollama is running without auth, `unset OPENAI_API_KEY` is acceptable. Use a placeholder token rather than a real cloud API key if your local server requires an Authorization header.

## llama.cpp server

Start a llama.cpp OpenAI-compatible server with the model name you want Claw to send:

```bash
llama-server -m ./models/qwen2.5-coder.gguf --host 127.0.0.1 --port 8080 --alias qwen2.5-coder
```

Then smoke-test through Claw:

```bash
export OPENAI_BASE_URL="http://127.0.0.1:8080/v1"
export OPENAI_API_KEY="local-dev-token"
claw --model "qwen2.5-coder" prompt "Reply exactly HELLO_WORLD_123"
```

## LM Studio

Start LM Studio's local server (Developer tab → Start Server, default port `1234`), or headless via `lms server start`. LM Studio commonly serves models under a bare alias with no dot or colon (for example `mistral-7b-instruct` or a custom name set in the model settings).

```bash
export OPENAI_BASE_URL="http://127.0.0.1:1234/v1"
claw --model "mistral-7b-instruct" prompt "Reply exactly HELLO_WORLD_123"
```

`OPENAI_API_KEY` can stay unset for LM Studio's default authless local server. Use the exact model identifier LM Studio reports (check `curl $OPENAI_BASE_URL/models`) if the bare alias above doesn't match what you loaded.

## vLLM or another OpenAI-compatible server

Start vLLM with an OpenAI-compatible API server:

```bash
vllm serve Qwen/Qwen2.5-Coder-7B-Instruct --host 127.0.0.1 --port 8000
```

Then route Claw to it:

```bash
export OPENAI_BASE_URL="http://127.0.0.1:8000/v1"
export OPENAI_API_KEY="local-dev-token"
claw --model "Qwen/Qwen2.5-Coder-7B-Instruct" prompt "Reply exactly HELLO_WORLD_123"
```

## mlx-lm (Apple Silicon)

On Apple Silicon, [mlx-lm](https://github.com/ml-explore/mlx-lm) gives meaningfully faster inference than llama.cpp-based backends for models under roughly 14B parameters.

Install and start the server:

```bash
pipx install mlx-lm
mlx_lm.server --model mlx-community/Qwen2.5-Coder-7B-Instruct-4bit --port 8080
```

Then route Claw to it:

```bash
export OPENAI_BASE_URL="http://127.0.0.1:8080/v1"
export OPENAI_API_KEY="local-dev-token"
claw --model "mlx-community/Qwen2.5-Coder-7B-Instruct-4bit" prompt "Reply exactly HELLO_WORLD_123"
```

mlx-lm serves models under their full Hugging Face repo ID. Use the exact `id` field from `curl $OPENAI_BASE_URL/models` for `--model`. A bare name like `qwen2.5-coder-7b-instruct` will fail model resolution before the request ever reaches the server.

## dory2-metal (Apple Silicon)

[dory2-metal](https://github.com/maralski/dory2-metal) serves one model, NVIDIA's Nemotron-Labs-Dory2.0-4B, on the GPU of a Mac. The download is 8.2 GB, of which 4 GB stay on disk:

```bash
brew install maralski/tap/dory2-metal
dory pull
dory serve
```

Then route Claw to it:

```bash
export OPENAI_BASE_URL="http://127.0.0.1:8427/v1"
claw --model "dory2-4b" prompt "Reply exactly HELLO_WORLD_123"
```

`OPENAI_API_KEY` can stay unset. The model can run its middle layers one to four times for each token, and the name chooses how often: `dory2-4b` uses four loops, `dory2-4b-k1` one. One loop is faster, but use four for tool workflows.

## OmniRoute and other remote OpenAI-compatible gateways

[OmniRoute](https://github.com/diegosouzapw/OmniRoute) is a third-party OpenAI-compatible AI gateway that can route requests to multiple providers. To use any remote OpenAI-compatible gateway with Claw, set `OPENAI_BASE_URL` to the gateway's `/v1` endpoint and provide your API key:

```bash
export OPENAI_BASE_URL="https://api.omniroute.ai/v1"
export OPENAI_API_KEY="your-omniroute-api-key"
claw --model "gpt-4" prompt "Reply exactly HELLO_WORLD_123"
```

To find the available model IDs on your gateway, use the `/models` endpoint:

```bash
curl -sS "$OPENAI_BASE_URL/models" \
  -H "Authorization: Bearer $OPENAI_API_KEY" | jq '.data[].id'
```

For local configuration, see your gateway's documentation for the correct base URL, API key format, and available model IDs. The same OPENAI_BASE_URL + OPENAI_API_KEY pattern applies to any OpenAI-compatible remote gateway.

## LLMTR

[LLMTR](https://llmtr.com) is an OpenAI-compatible gateway. Use the same client: set `OPENAI_BASE_URL` to `https://llmtr.com/v1` and `OPENAI_API_KEY` to a bearer key (`llmtr-...`).

```bash
export OPENAI_BASE_URL="https://llmtr.com/v1"
export OPENAI_API_KEY="llmtr-..."
claw --model "local/llmtr/qwen3-8-27b" prompt "Reply exactly HELLO_WORLD_123"
```

Send the catalog id unchanged. `llmtr/qwen3-8-27b` already starts with the gateway name, so that prefix stays on the wire. The `local/` hatch only selects the OpenAI-compatible transport and is removed before the request. A bare `qwen/` or `qwen-` name is a DashScope route and will not reach LLMTR, so vendor-prefixed ids need the same hatch: `local/<vendor>/<model>`.

Claw asks for up to 64,000 output tokens on these routes. LLMTR rejects a request whose `max_tokens` is above the model's output limit, so pick a model that allows at least that much. `llmtr/qwen3-8-27b` allows 262,144. Each model's limit is listed as `top_provider.max_completion_tokens` in the catalog below.

The public model list does not need a key:

```bash
curl -sS "https://llmtr.com/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.top_provider.max_completion_tokens)"'
```

## MartLLM

[MartLLM](https://martllm.com) is a pay-as-you-go OpenAI-compatible gateway (prepaid, no free tier). Set `OPENAI_BASE_URL` to `https://api.martllm.com/v1` and `OPENAI_API_KEY` to a bearer key (`mart_...`; keys made before the rename start with `ull_` and still work).

```bash
export OPENAI_BASE_URL="https://api.martllm.com/v1"
export OPENAI_API_KEY="mart_..."
claw --model "local/deepseek/deepseek-v4-flash" prompt "Reply exactly HELLO_WORLD_123"
```

MartLLM ids are vendor-prefixed (`deepseek/deepseek-v4-flash`, `moonshotai/kimi-k2.6`, `qwen/qwen3.8-flash`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the catalog id goes out unchanged. Some prefixes would otherwise pick a native route; a bare `qwen/qwen3.8-flash`, for example, goes to DashScope and asks for `DASHSCOPE_API_KEY`.

Claw asks for up to 64,000 output tokens on these routes. MartLLM does not reject that on a model with a smaller output limit (for example `aion-labs/aion-3-0-mini`, 32,768); the answer is simply bounded by the model's limit, listed as `max_output_tokens` in the catalog below.

The public model list does not need a key:

```bash
curl -sS "https://api.martllm.com/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.max_output_tokens)"'
```

## Standard Compute

[Standard Compute](https://standardcompute.com) is an OpenAI-compatible gateway. Set `OPENAI_BASE_URL` to `https://api.stdcmpt.com/v1` and `OPENAI_API_KEY` to your Standard Compute key.

```bash
export STANDARDCOMPUTE_API_KEY="your-standardcompute-api-key"
export OPENAI_BASE_URL="https://api.stdcmpt.com/v1"
export OPENAI_API_KEY="$STANDARDCOMPUTE_API_KEY"
claw --model "local/StandardCompute" prompt "Reply exactly HELLO_WORLD_123"
```

`StandardCompute` is the routed model: the router picks from the models enabled on your account using your quality preference, so harder tasks go to stronger models and simpler ones to cheaper models ([routing docs](https://docs.standardcompute.com/models#smart-routing)). It is a bare name on a remote gateway, so it needs the `local/` hatch, which selects the OpenAI-compatible transport and is removed before the request.

To pin one model, use a vendor-prefixed id from the catalog with the same hatch, for example `--model "local/deepseek/deepseek-v4-flash"`. A bare vendor prefix can pick a native route instead of the gateway.

The public model list does not need a key:

```bash
curl -sS "https://api.stdcmpt.com/v1/models" | jq -r '.data[].id'
```

See the [Standard Compute docs](https://docs.standardcompute.com) for keys and account setup.

## HopBase

[HopBase](https://hop-base.com) is an OpenAI-compatible API for Claude, GPT, GLM, DeepSeek, Qwen, and other model families. Set `OPENAI_BASE_URL` to `https://api.hop-base.com/v1` and `OPENAI_API_KEY` to your HopBase key.

```bash
export HOPBASE_API_KEY="your-hopbase-api-key"
export OPENAI_BASE_URL="https://api.hop-base.com/v1"
export OPENAI_API_KEY="$HOPBASE_API_KEY"
claw --model "local/glm-5.3-flash" prompt "Reply exactly HELLO_WORLD_123"
```

HopBase ids are bare names without a vendor prefix (`glm-5.3-flash`, `gpt-5.6-luna`, `claude-sonnet-5-5`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. Without it, a bare `claude-` id picks the native Anthropic route, and a bare `qwen-` or `kimi-` id goes to DashScope.

The model list needs your key and shows the ids that key can call:

```bash
curl -sS "https://api.hop-base.com/v1/models" \
  -H "Authorization: Bearer $OPENAI_API_KEY" | jq -r '.data[].id'
```

See the [HopBase docs](https://hop-base.com/en/docs) for keys and account setup.

## Requesty

[Requesty](https://www.requesty.ai) is an OpenAI-compatible gateway that routes to first-party providers such as OpenAI, Anthropic, and Google. Set `OPENAI_BASE_URL` to `https://router.requesty.ai/v1` (or `https://router.eu.requesty.ai/v1` for the EU endpoint) and `OPENAI_API_KEY` to your Requesty key.

```bash
export REQUESTY_API_KEY="your-requesty-api-key"
export OPENAI_BASE_URL="https://router.requesty.ai/v1"
export OPENAI_API_KEY="$REQUESTY_API_KEY"
claw --model "local/anthropic/claude-sonnet-5-5" prompt "Reply exactly HELLO_WORLD_123"
```

Requesty ids are vendor-prefixed (`openai/gpt-4o-mini`, `anthropic/claude-sonnet-5-5`, `google/gemini-3.6-flash`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the catalog id goes out unchanged. Without it, an `anthropic/` id picks the native Anthropic route and asks for `ANTHROPIC_API_KEY`.

Requesty also serves the Anthropic Messages API, so the native route works as well: set `ANTHROPIC_BASE_URL` to `https://router.requesty.ai` (no `/v1`) and `ANTHROPIC_API_KEY` to the same key, then run `--model "anthropic/claude-sonnet-5-5"`.

The public model list does not need a key:

```bash
curl -sS "https://router.requesty.ai/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.max_output_tokens)"'
```

See the [Requesty docs](https://docs.requesty.ai) for keys and account setup.

## WorldRouter

[WorldRouter](https://www.worldrouter.ai) is an OpenAI-compatible gateway for Claude, GPT, Gemini, DeepSeek, Kimi, and GLM models. Set `OPENAI_BASE_URL` to `https://inference-api.worldrouter.ai/v1` and `OPENAI_API_KEY` to your WorldRouter key.

```bash
export WORLDROUTER_API_KEY="your-worldrouter-api-key"
export OPENAI_BASE_URL="https://inference-api.worldrouter.ai/v1"
export OPENAI_API_KEY="$WORLDROUTER_API_KEY"
claw --model "local/deepseek-v4-flash" prompt "Reply exactly HELLO_WORLD_123"
```

WorldRouter ids are bare names without a vendor prefix (`deepseek-v4-flash`, `gpt-5.4`, `claude-sonnet-5-5`, `gemini-4-neon`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. Without it, a bare `claude-` id picks the native Anthropic route and asks for `ANTHROPIC_API_KEY`.

WorldRouter also serves the Anthropic Messages API, so the native route works as well: set `ANTHROPIC_BASE_URL` to `https://inference-api.worldrouter.ai` (no `/v1`) and `ANTHROPIC_API_KEY` to the same key, then run `--model "claude-sonnet-5-5"`.

The model list needs your key and shows the ids that key can call:

```bash
curl -sS "https://inference-api.worldrouter.ai/v1/models" \
  -H "Authorization: Bearer $OPENAI_API_KEY" | jq -r '.data[].id'
```

See the [WorldRouter quickstart](https://www.worldrouter.ai/docs/quickstart) for keys and account setup.

## onomeo

[onomeo](https://web.archive.org/web/20261108044908/https://onomeo.com/) is an OpenAI-compatible gateway for Claude, GPT, Gemini and DeepSeek models. Set `OPENAI_BASE_URL` to `https://onomeo.com/v1` and `OPENAI_API_KEY` to your onomeo key.

```bash
export ONOMEO_API_KEY="your-onomeo-api-key"
export OPENAI_BASE_URL="https://onomeo.com/v1"
export OPENAI_API_KEY="$ONOMEO_API_KEY"
claw --model "local/deepseek-v4.1-flash" prompt "Reply exactly HELLO_WORLD_123"
```

onomeo ids are bare names without a vendor prefix (`deepseek-v4.1-flash`, `claude-sonnet-5.5`, `gpt-6.2-sol`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. Without it, a bare `claude-` id picks the native Anthropic route and asks for `ANTHROPIC_API_KEY`.

onomeo also serves the Anthropic Messages API, so the native route works as well: set `ANTHROPIC_BASE_URL` to `https://onomeo.com` (no `/v1`) and `ANTHROPIC_API_KEY` to the same key, then run `--model "claude-sonnet-5.5"`.

The model list needs your key and shows the ids that key can call:

```bash
curl -sS "https://onomeo.com/v1/models" \
  -H "Authorization: Bearer $OPENAI_API_KEY" | jq -r '.data[].id'
```

See the [onomeo integration guides](https://onomeo.com/integrations) for keys and account setup.

## Straitly

[Straitly](https://straitly.ai) is an AI gateway with one OpenAI-compatible API key for 150+ models, including Claude, GPT, Gemini, Grok and DeepSeek. Set `OPENAI_BASE_URL` to `https://api.straitly.ai/v1` and `OPENAI_API_KEY` to your Straitly key.

```bash
export STRAITLY_API_KEY="your-straitly-api-key"
export OPENAI_BASE_URL="https://api.straitly.ai/v1"
export OPENAI_API_KEY="$STRAITLY_API_KEY"
claw --model "local/deepseek/deepseek-v4-1-flash" prompt "Reply exactly HELLO_WORLD_123"
```

Straitly ids are vendor-prefixed (`owner/model`, such as `deepseek/deepseek-v4-1-flash`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the catalog id goes out unchanged. Without it, an id that starts with `anthropic/` picks the native Anthropic route and asks for `ANTHROPIC_API_KEY`.

Claw asks for up to 64,000 output tokens on these routes, so pick a model whose output limit is at least that. `deepseek/deepseek-v4-1-flash` allows 1,048,576. Each model's limit is listed as `top_provider.max_completion_tokens` in the catalog below.

The public model list does not need a key:

```bash
curl -sS "https://api.straitly.ai/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.context_length)\t\(.top_provider.max_completion_tokens)"'
```

See the [Straitly quickstart](https://straitly.ai/docs/quickstart) for keys and account setup.

## TeamoRouter

[TeamoRouter](https://teamorouter.com) is an OpenAI-compatible gateway for GLM, Kimi, DeepSeek, Qwen, Claude, GPT, Gemini and other model families behind one key. Set `OPENAI_BASE_URL` to `https://api.teamorouter.com/v1` and `OPENAI_API_KEY` to your TeamoRouter key.

```bash
export TEAMOROUTER_API_KEY="your-teamorouter-api-key"
export OPENAI_BASE_URL="https://api.teamorouter.com/v1"
export OPENAI_API_KEY="$TEAMOROUTER_API_KEY"
claw --model "local/glm-5.3" prompt "Reply exactly HELLO_WORLD_123"
```

TeamoRouter ids are bare names without a vendor prefix (`glm-5.3`, `deepseek-v4-flash`, `claude-sonnet-5-5`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. Without it, a bare `claude-` id picks the native Anthropic route, and a bare `qwen` or `kimi` id goes to DashScope.

Claw asks for up to 64,000 output tokens on these routes. `glm-5.3`, `deepseek-v4-flash` and `claude-sonnet-5-5` accept that; models with a lower cap list it as `max_output_tokens` in the public catalog, which does not need a key:

```bash
curl -sS "https://api.teamorouter.com/v1/models/pricing" \
  | jq -r '.models[] | "\(.id)\t\(.context_window)\t\(.max_output_tokens)"'
```

See the [TeamoRouter docs](https://teamorouter.com/docs) for keys and account setup.

## TrustedRouter

[TrustedRouter](https://trustedrouter.com) is an OpenAI-compatible gateway that routes to Anthropic, OpenAI, Google, DeepSeek and other providers behind one key. Set `OPENAI_BASE_URL` to `https://api.trustedrouter.com/v1` and `OPENAI_API_KEY` to your TrustedRouter key.

```bash
export TRUSTEDROUTER_API_KEY="your-trustedrouter-api-key"
export OPENAI_BASE_URL="https://api.trustedrouter.com/v1"
export OPENAI_API_KEY="$TRUSTEDROUTER_API_KEY"
claw --model "local/deepseek/deepseek-v4-flash" prompt "Reply exactly HELLO_WORLD_123"
```

TrustedRouter ids are vendor-prefixed (`deepseek/deepseek-v4-flash`, `anthropic/claude-sonnet-4.5`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the catalog id goes out unchanged. Without it, an `anthropic/` id picks the native Anthropic route and asks for `ANTHROPIC_API_KEY`. The routed model `trustedrouter/auto`, which picks a model per request, takes the same hatch: `--model "local/trustedrouter/auto"`.

Claw asks for up to 64,000 output tokens on these routes, so pick a model whose output limit is at least that. `deepseek/deepseek-v4-flash` allows 393,216. Each model's limit is listed as `top_provider.max_completion_tokens` in the catalog below.

The public model list does not need a key:

```bash
curl -sS "https://api.trustedrouter.com/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.context_length)\t\(.top_provider.max_completion_tokens)"'
```

See the [TrustedRouter docs](https://trustedrouter.com/docs) for keys and account setup.

## Impact Relay

[Impact Relay](https://impact-relay.com) is a pay-per-token OpenAI-compatible gateway with one key and one prepaid balance for GPT, Claude, Gemini, Grok and other models. Set `OPENAI_BASE_URL` to `https://api.impact-relay.com/v1` and `OPENAI_API_KEY` to your Impact Relay key (`sk-imp-...`).

```bash
export IMPACT_RELAY_API_KEY="sk-imp-..."
export OPENAI_BASE_URL="https://api.impact-relay.com/v1"
export OPENAI_API_KEY="$IMPACT_RELAY_API_KEY"
claw --model "local/deepseek-v4.1-flash-free" prompt "Reply exactly HELLO_WORLD_123"
```

Impact Relay ids are bare names without a vendor prefix (`gpt-6.2-sol`, `claude-sonnet-5-5`, `grok-4.7`, `deepseek-v4.1-flash-free`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. Without it, a bare `claude-` id picks the native Anthropic route, a bare `grok-` id goes to xAI, and a bare `kimi-` id goes to DashScope.

Claw asks for up to 64,000 output tokens on these routes. Impact Relay does not reject that on a model with a smaller output limit (for example `deepseek-v4.1-flash-free`, 32,000); the answer is simply bounded by the model's limit, listed as `max_output_tokens` in the catalog below. Ids that end in `-free` are priced at zero.

The public model list does not need a key:

```bash
curl -sS "https://api.impact-relay.com/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.context_length)\t\(.max_output_tokens)"'
```

See the [Impact Relay docs](https://impact-relay.com/docs) for keys and account setup.

## Infer

[Infer](https://infer.flow7.org) is a prepaid OpenAI-compatible API for GPT, Claude, Gemini, Grok and other models, with up to four routes per model. Set `OPENAI_BASE_URL` to `https://infer.flow7.org/v1` and `OPENAI_API_KEY` to your Infer key.

```bash
export INFER_API_KEY="your-infer-api-key"
export OPENAI_BASE_URL="https://infer.flow7.org/v1"
export OPENAI_API_KEY="$INFER_API_KEY"
claw --model "local/infer/gpt-6.2-sol:low-cost" prompt "Reply exactly HELLO_WORLD_123"
```

Infer ids are `infer/<model>:<route>` (`infer/gpt-6.2-sol:low-cost`, `infer/claude-sonnet-5-5:low-cost`, `infer/grok-4.7:low-cost`). The suffix picks the route: `:low-cost`, `:balanced`, `:stable` or `:official` (see the [routes table](https://infer.flow7.org/docs)). Put `local/` in front of every id: the hatch selects the OpenAI-compatible transport and is removed, so the catalog id goes out unchanged, `infer/` prefix included.

Claw asks for up to 64,000 output tokens on these routes, or 32,000 when the id contains `opus`. The three ids above allow 128,000 or more. Each model's limit is the last column of the catalog command below.

Claw sends no reasoning setting unless you pass `--reasoning-effort`. It does not send Infer's `reasoning_details` record back after a tool call, so tool sessions with reasoning turned on were not checked.

The public catalog does not need a key:

```bash
curl -sS "https://infer.flow7.org/api/public/catalog" \
  | jq -r '.models[] | select(.kind | endswith("generation") | not) | .runtime as $r | .tiers[] | select(.available) | "\(.selector)\t\($r.max_context_tokens)\t\($r.max_output_tokens)"'
```

See the [Infer docs](https://infer.flow7.org/docs) for keys and account setup.

## TopxAI

[TopxAI](https://api.topxai.xyz) provides the TopxAI text models `topx-pip` (fast), `topx-arc` (balanced) and `topx-orb` (most capable) through an OpenAI-compatible API, billed in USD per model from prepaid credit or a monthly plan. Set `OPENAI_BASE_URL` to `https://api.topxai.xyz/v1` and `OPENAI_API_KEY` to your TopxAI key.

```bash
export TOPXAI_API_KEY="your-topxai-api-key"
export OPENAI_BASE_URL="https://api.topxai.xyz/v1"
export OPENAI_API_KEY="$TOPXAI_API_KEY"
claw --model "local/topx-arc" prompt "Reply exactly HELLO_WORLD_123"
```

TopxAI ids are bare names without a vendor prefix (`topx-pip`, `topx-arc`, `topx-orb`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. Without it, Claw rejects a bare hosted id that has no `provider/` prefix and no dot or colon tag.

Claw asks for up to 64,000 output tokens on these routes. All three models allow 128,000 output tokens and a 1,000,000-token context window, listed by the public price feed, which does not need a key:

```bash
curl -sS "https://api.topxai.xyz/api/pricing" \
  | jq -r '.data[] | "\(.model_name)\t\(.context_window)\t\(.max_output)"'
```

`GET /v1/models` with your key lists the ids that key can call. See the [TopxAI API key guide](https://api.topxai.xyz/docs/create-an-api-key-and-choose-a-route) for keys and [pricing](https://api.topxai.xyz/pricing) for prices.

## bf16.ai

[bf16.ai](https://bf16.ai) provides an OpenAI-compatible API at `https://api.bf16.ai/v1` (plus an Anthropic Messages endpoint at `https://api.bf16.ai` without `/v1`) for 1M-context uncensored open-weight models and smart-router aliases, billed pay-per-token in USD from prepaid credit. Set `OPENAI_BASE_URL` to `https://api.bf16.ai/v1` and `OPENAI_API_KEY` to your bf16.ai key (`sk-bf16-v1-...`).

```bash
export BF16_API_KEY="sk-bf16-v1-..."
export OPENAI_BASE_URL="https://api.bf16.ai/v1"
export OPENAI_API_KEY="$BF16_API_KEY"
claw --model "local/deepseek/deepseek-v4.1-flash-uncensored" prompt "Reply exactly HELLO_WORLD_123"
```

bf16.ai model ids are slash-prefixed (`deepseek/deepseek-v4.1-flash-uncensored`, `deepseek/deepseek-v4.1-flash-uncensored-fast`, `zai-org/glm-5.3-uncensored`, `zai-org/glm-5.3-flash-uncensored`, `moonshotai/kimi-k3.1-pro-uncensored`, `qwen/qwen4-35b-a3b-uncensored`, `bf16/deepseek-v4.1-flash-1017-exl3-2.5bpw`), along with smart-router aliases (`bf16/auto`, `bf16/auto:fast`, `bf16/auto:coding`, `bf16/auto:reasoning`). Put `local/` in front of every id: the hatch selects the OpenAI-compatible transport and is removed, so the exact catalog id goes out unchanged.

Claw asks for up to 64,000 output tokens on these routes. Every model and router alias in the bf16.ai catalog has a 1,048,576-token context window and an output limit of at least 65,536 tokens (`65,536` for `bf16/auto*` and `bf16/deepseek-v4.1-flash-1017-exl3-2.5bpw`, `130,000` for `deepseek/deepseek-v4.1-flash-uncensored*`, and `131,072` for `zai-org/*`, `moonshotai/*`, and `qwen/*`).

The public model list does not need a key:

```bash
curl -sS "https://api.bf16.ai/v1/models" \
  | jq -r '.data[] | "\(.id)\t\(.context_length)\t\(.max_output_tokens)"'
```

See the [bf16.ai docs](https://bf16.ai/docs) for setup details, [API Keys](https://bf16.ai/dashboard/keys) to create a key, and [pricing](https://bf16.ai/pricing) for per-model rates.

## Lunomi

[Lunomi](https://lunomi.io) provides an OpenAI-compatible API at `https://api.lunomi.io/v1` (plus an Anthropic Messages endpoint at `https://api.lunomi.io` without `/v1`) for 1M-context uncensored open-weight models (`deepseek-v4.1-flash-uncensored`, `deepseek-v4.1-flash-uncensored-nothink`, `qwen4-35b-a3b-uncensored`, and `qwen4-35b-a3b-uncensored-nothink`), billed pay-per-token in USD from prepaid credit. Set `OPENAI_BASE_URL` to `https://api.lunomi.io/v1` and `OPENAI_API_KEY` to your Lunomi key.

```bash
export LUNOMI_API_KEY="your-lunomi-api-key"
export OPENAI_BASE_URL="https://api.lunomi.io/v1"
export OPENAI_API_KEY="$LUNOMI_API_KEY"
claw --model "local/deepseek-v4.1-flash-uncensored" prompt "Reply exactly HELLO_WORLD_123"
```

Lunomi model ids are bare names without a vendor prefix (`deepseek-v4.1-flash-uncensored`, `deepseek-v4.1-flash-uncensored-nothink`, `qwen4-35b-a3b-uncensored`, `qwen4-35b-a3b-uncensored-nothink`). Put `local/` in front of every id: the hatch selects the OpenAI-compatible transport and is removed, so the exact id goes out unchanged (without `local/`, Claw rejects bare hosted ids such as `qwen4-35b-a3b-uncensored` that have no `provider/` prefix and no dot or colon tag).

All four models support a 1,048,576-token context window and up to 32,768 output tokens. `GET /v1/models` requires your API key and lists the available model ids:

```bash
curl -sS "https://api.lunomi.io/v1/models" \
  -H "Authorization: Bearer $LUNOMI_API_KEY" \
  | jq -r '.data[].id'
```

See the [Lunomi docs](https://lunomi.io/docs) for setup details, [API Keys](https://lunomi.io/keys) to create a key, and [pricing](https://lunomi.io/pricing) for per-model rates.

## Atlara

[Atlara](https://atlara.ai) is a local-first, OpenAI-compatible AI API: the Atlara desktop app runs open models on your own computer, and `https://api.atlara.ai/v1` serves open and proprietary models in the cloud with one key. Set `OPENAI_BASE_URL` to `https://api.atlara.ai/v1` and `OPENAI_API_KEY` to your Atlara key.

```bash
export ATLARA_API_KEY="your-atlara-api-key"
export OPENAI_BASE_URL="https://api.atlara.ai/v1"
export OPENAI_API_KEY="$ATLARA_API_KEY"
claw --model "local/DeepSeek-V4.1-Flash" prompt "Reply exactly HELLO_WORLD_123"
```

Atlara model ids are mostly bare names (`DeepSeek-V4.1-Flash`, `GLM-5.3`, `claude-haiku-5.5`), with a few vendor-prefixed ones (`deepseek/deepseek-v4-flash`). Put `local/` in front of every id: the hatch selects the OpenAI-compatible transport and is removed, so the exact id goes out unchanged.

Claw asks for up to 64,000 output tokens on these routes, or 32,000 when the id contains `opus`. For ids that start with `deepseek-v4` after the last slash (case-insensitive, so `DeepSeek-V4.1-Flash` too), Claw also sends `thinking: {"type": "enabled"}` and echoes `reasoning_content` in later turns; Atlara accepts both.

`GET /v1/models` requires your API key and lists the available model ids. The list also includes some image, embedding and audio models; use a chat model with Claw:

```bash
curl -sS "https://api.atlara.ai/v1/models"   -H "Authorization: Bearer $ATLARA_API_KEY"   | jq -r '.data[].id'
```

See the [Atlara API docs](https://cloud.atlara.ai/docs) for setup details; keys are created in the [Atlara dashboard](https://cloud.atlara.ai).

## airub

[airub](https://airub.ru) is an API gateway available from Russia: one API key for GPT, Claude, Gemini, Grok and other models, paid in roubles. It provides an OpenAI-compatible API at `https://api.airub.ru/v1` (plus an Anthropic Messages endpoint at `https://api.airub.ru` without `/v1`). Set `OPENAI_BASE_URL` to `https://api.airub.ru/v1` and `OPENAI_API_KEY` to your airub key (`sk-airub-...`).

```bash
export AIRUB_API_KEY="sk-airub-..."
export OPENAI_BASE_URL="https://api.airub.ru/v1"
export OPENAI_API_KEY="$AIRUB_API_KEY"
claw --model "local/claude-sonnet-5-5" prompt "Reply exactly HELLO_WORLD_123"
```

airub ids are bare names without a vendor prefix (`claude-sonnet-5-5`, `gpt-5.4-mini`, `grok-4.7`). Using `local/` in front of every airub id keeps the setup consistent: the hatch selects the OpenAI-compatible transport and is removed, so the id goes out unchanged. It is required for `claude-` and `grok-` ids, which otherwise pick the native Anthropic and xAI routes; a bare `gpt-` id such as `gpt-5.4-mini` already uses `OPENAI_BASE_URL`.

Claw talks to these routes through `/chat/completions`. On airub, `gpt-5.4` accepts only the Responses format ([airub docs](https://airub.ru/docs/clients/github-copilot), in Russian), and `gpt-6.2-astra` calls tools only through `/v1/responses` (an observation on airub's API, not something Claw controls), so pick another model for Claw.

By default Claw asks for up to 64,000 output tokens on these routes (32,000 when the id contains `opus`), subject to any model-specific cap Claw applies to the final id.

`GET /v1/models` requires your API key and lists the available model ids:

```bash
curl -sS "https://api.airub.ru/v1/models" \
  -H "Authorization: Bearer $AIRUB_API_KEY" \
  | jq -r '.data[].id'
```

See the [airub docs](https://airub.ru/docs) (in Russian) for setup details; keys are created in the airub account, and per-model rates are on the [models page](https://airub.ru/models).

## Kunavo

A bare `claude-haiku-4-5` selects Anthropic even if `OPENAI_BASE_URL` points to Kunavo. Give Claw `local/claude-haiku-4-5` to select the OpenAI-compatible transport. Claw removes `local/` before sending the request. Here the server is remote and receives your prompt and any context Claw includes.

Kunavo lists media models alongside chat models. With `KUNAVO_API_KEY` already set, use [model discovery](https://kunavo.com/openapi.json) to find chat IDs that advertise both streaming and function calling:

```bash
printf 'Authorization: Bearer %s\n' "$KUNAVO_API_KEY" |
  curl -fsS -H @- https://api.kunavo.com/v1/models |
  jq -r '.data[] | select(.kunavo.endpoint == "chat")
    | select((.kunavo.capabilities // []) | contains(["streaming", "function"])) | .id'
```

If the list includes `claude-haiku-4-5`, try this billable prompt from an empty directory. The two environment overrides apply only to this command.

```bash
OPENAI_BASE_URL=https://api.kunavo.com/v1 OPENAI_API_KEY="$KUNAVO_API_KEY" \
  claw --model local/claude-haiku-4-5 prompt "Reply exactly ROUTE_OK"
```

For a model-not-found error, keep `local/` and replace everything after it with an exact ID from the list. Claw's short aliases can expand to a different ID.

## Hopscotch

[Hopscotch](https://hopscotchlabs.ai) is an OpenAI-compatible LLM router: one API key for models from many providers. Set `OPENAI_BASE_URL` to `https://api.hopscotchlabs.ai/v1` and `OPENAI_API_KEY` to your Hopscotch key.

```bash
export HOPSCOTCH_API_KEY="your-hopscotch-api-key"
export OPENAI_BASE_URL="https://api.hopscotchlabs.ai/v1"
export OPENAI_API_KEY="$HOPSCOTCH_API_KEY"
claw --model "local/z-ai/glm-5.3" prompt "Reply exactly HELLO_WORLD_123"
```

Hopscotch ids are pinned `provider/model` pairs (`z-ai/glm-5.3`, `google-aistudio/gemini-4-neon`, `anthropic/claude-sonnet-5-5`); a bare model name returns `400 model_id_not_pinned`. Put `local/` in front of every id: the hatch selects the OpenAI-compatible transport and is removed, so the pinned id goes out unchanged. Without it, an id that starts with `anthropic/` picks the native Anthropic route and asks for `ANTHROPIC_API_KEY`.

Claw asks for up to 64,000 output tokens on these routes and sends them as `max_tokens`. `z-ai/glm-5.3` allows 128,000 and handles streaming and tool calls.

`GET /v1/models` requires your API key and lists the available ids:

```bash
curl -sS "https://api.hopscotchlabs.ai/v1/models" \
  -H "Authorization: Bearer $HOPSCOTCH_API_KEY" \
  | jq -r '.data[].id'
```

Hopscotch also serves `POST /v1/embeddings`, so the workspace RAG service (`claw-rag-service`) can index and query through it. Embedding ids are pinned too; `cohere/embed-english-v3.0` returns 1024-dimension vectors.

```bash
export CLAW_RAG_EMBEDDING_BASE_URL="https://api.hopscotchlabs.ai/v1"
export CLAW_RAG_OPENAI_API_KEY="$HOPSCOTCH_API_KEY"
export CLAW_RAG_EMBEDDING_MODEL="cohere/embed-english-v3.0"
claw-rag-service ingest --workspace .
```

An index keeps the vectors of the model that built it, so re-run `ingest` into a new `--db` after changing `CLAW_RAG_EMBEDDING_MODEL`.

See the [Hopscotch integration docs](https://docs.hopscotchlabs.ai/integrations/overview) for setup details; keys are created in the [Hopscotch dashboard](https://platform.hopscotchlabs.ai/keys).

## Cheaper Inference

Use the [public catalog](https://api.cheaperinference.com/public/models) to find models that support streaming, tool calls and Chat Completions. This lookup needs no key and runs no inference. The columns are the exact model ID, maximum output tokens and input/output prices in USD per million tokens.

```bash
curl -fsS --max-time 30 https://api.cheaperinference.com/public/models |
  jq -r '.models[]
    | select(.model_type == "text" and .supports_streaming)
    | select(.features | index("tool-use"))
    | select(.supported_endpoints | index("/v1/chat/completions"))
    | [.id, .max_output_tokens, .input_per_million, .output_per_million] | @tsv'
```

For a live, billable prompt, set `CHEAPER_INFERENCE_API_KEY` to a [Cheaper Inference key](https://platform.cheaperinference.com/dashboard/keys) with inference access. The following settings apply only to this invocation of Claw.

```bash
OPENAI_BASE_URL="https://api.cheaperinference.com/v1" \
OPENAI_API_KEY="${CHEAPER_INFERENCE_API_KEY:?Set CHEAPER_INFERENCE_API_KEY first}" \
  claw --model "local/gpt-5.4-mini" prompt "Reply exactly HELLO_WORLD_123"
```

Claw removes `local/` before sending the request. Keep that prefix when substituting a catalog ID, including IDs containing a slash. The request still goes to the hosted API. Claw defaults to `max_completion_tokens: 64000` for `gpt-5.4-mini`. If you switch models, check the output limit in the catalog.

## AtmoRouter

[AtmoRouter](https://atmorouter.dev) is a prepaid, pay-as-you-go OpenAI-compatible gateway at `https://atmorouter.dev/v1` (with an Anthropic Messages endpoint at `https://atmorouter.dev`). Inspect the [public model catalog](https://atmorouter.dev/v1/models) to check exact `prefix/model` IDs, maximum output tokens, and input/output prices in USD per million tokens. This lookup needs no key and runs no inference.

```bash
curl -fsS --max-time 30 https://atmorouter.dev/v1/models |
  jq -r '.data[] | [.id, .max_output_tokens, .pricing.input, .pricing.output] | @tsv'
```

For a live, billable prompt, set `ATMOROUTER_API_KEY` to a key from your AtmoRouter account. The environment overrides below apply only to this invocation of Claw.

```bash
OPENAI_BASE_URL="https://atmorouter.dev/v1" \
OPENAI_API_KEY="${ATMOROUTER_API_KEY:?Set ATMOROUTER_API_KEY first}" \
  claw --model "local/zai/glm-5.4" prompt "Reply exactly HELLO_WORLD_123"
```

Claw removes `local/` before sending the request, so the slash-separated ID (`zai/glm-5.4`) goes out unchanged over the OpenAI-compatible transport while still targeting the remote hosted API. Keep the `local/` prefix when switching to another catalog ID (for example `local/ds/deepseek-v4-pro` or `local/grok/grok-4.7`). `zai/glm-5.4` advertises `max_output_tokens: 131072` in the catalog, above Claw's 64,000 `max_tokens` default; check the catalog's output limit before selecting another model. See the [AtmoRouter quickstart](https://atmorouter.dev/docs/quickstart) and [pricing](https://atmorouter.dev/pricing) for setup and billing details.

## Xindu

[Xindu](https://xindu.xyz) provides an OpenAI-compatible gateway at `https://xindu.xyz/v1`. `GET /v1/models` is key-scoped and returns the models enabled for your key alongside non-chat media or embedding entries; with `XINDU_API_KEY` set, filter for chat-capable IDs without running inference:

```bash
printf 'Authorization: Bearer %s\n' "${XINDU_API_KEY:?Set XINDU_API_KEY first}" |
  curl -fsS --max-time 30 -H @- https://xindu.xyz/v1/models |
  jq -r '.data[]
    | select(
        ((.supported_endpoint_types // []) | length == 0)
        or ((.supported_endpoint_types // []) | any(. == "openai" or . == "chat" or . == "chat-completions" or . == "openai-response"))
      )
    | .id
    | select(test("(^|/)(text-embedding|embedding|bge-|rerank|whisper|tts-|gpt-image|dall-e|flux|sdxl|stable-diffusion|midjourney|mj-|suno|sora|veo|kling|runway|luma|pika|seedance|wan2|hunyuan-video|vidu|cogvideo)"; "i") | not)'
```

For a live, billable prompt, pass `OPENAI_BASE_URL` and `OPENAI_API_KEY` for a single Claw invocation:

```bash
OPENAI_BASE_URL="https://xindu.xyz/v1" \
OPENAI_API_KEY="${XINDU_API_KEY:?Set XINDU_API_KEY first}" \
  claw --model "local/gpt-5.4-mini" prompt "Reply exactly HELLO_WORLD_123"
```

Claw removes `local/` before sending the request over `/chat/completions`, so exact catalog IDs (including `claude-*`, `grok-*`, `qwen-*`, `kimi-*`, or `vendor/model`) stay on `https://xindu.xyz/v1` rather than routing to native Anthropic, xAI, or DashScope endpoints. Claw asks for up to 64,000 output tokens by default on these routes (or 32,000 when the ID contains `opus`); replace `gpt-5.4-mini` after `local/` with a chat model ID returned for your key, and check [Xindu docs](https://xindu.xyz/docs) for key setup and per-model limits.

## BullModel

[BullModel](https://www.bullmodel.com) provides an OpenAI-compatible gateway at `https://api.bullmodel.com/v1` (alongside an Anthropic Messages endpoint at `https://api.bullmodel.com`). Inspect the public model catalog at `www.bullmodel.com/assets/model-catalog.json` for in-stock model IDs and context windows without an API key, or query `GET https://api.bullmodel.com/v1/models` with your key:

```bash
curl -fsS --max-time 30 https://www.bullmodel.com/assets/model-catalog.json |
  jq -r '.models[] | select(.inStock == true) | [.id, .ctx] | @tsv'
```

For a live, billable prompt, create an API key in the [BullModel Console](https://www.bullmodel.com/console/) and pass `OPENAI_BASE_URL` and `OPENAI_API_KEY` for a single Claw invocation:

```bash
OPENAI_BASE_URL="https://api.bullmodel.com/v1" \
OPENAI_API_KEY="${BULLMODEL_API_KEY:?Set BULLMODEL_API_KEY first}" \
  claw --model "local/deepseek-v4.1-flash" prompt "Reply exactly HELLO_WORLD_123"
```

Claw strips `local/` before sending the request over `/v1/chat/completions`, so model IDs (such as `deepseek-v4.1-flash`, `gpt-5.4-mini`, or `claude-sonnet-5.5`) stay routed through `https://api.bullmodel.com/v1`. See the [BullModel docs](https://www.bullmodel.com/docs) and [model list](https://www.bullmodel.com/models) for setup details.

## AIGROW

[AIGROW](https://aigrow.gg/ai-api) is an independent reseller of prepaid API access to Claude, GPT, Gemini, Grok, Qwen, and Kimi models. It serves OpenAI Chat Completions at `https://aigrow.gg/v1`. The model list, with context windows and per-token prices, is public and needs no key:

```bash
curl -fsS --max-time 30 https://aigrow.gg/v1/models |
  jq -r '.data[] | [.id, .context_window] | @tsv'
```

For a live, billable prompt, create a key in the [AIGROW dashboard](https://aigrow.gg/dashboard/api) (prepaid credit, no free tier) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://aigrow.gg/v1" \
OPENAI_API_KEY="${AIGROW_API_KEY:?Set AIGROW_API_KEY first}" \
  claw --model "local/gpt-6.2-sol" prompt "Reply exactly HELLO_WORLD_123"
```

AIGROW ids have no vendor prefix (`gpt-6.2-sol`, `gemini-4-hydrogen`, `grok-4.7`). Keep `local/` in front of them: Claw removes it before sending the request, and the id reaches AIGROW unchanged.

Claude models also answer on the Anthropic Messages API, so the native route works for them: set `ANTHROPIC_BASE_URL` to `https://aigrow.gg` (no `/v1`) and `ANTHROPIC_API_KEY` to the same key, then run `--model "claude-sonnet-5.5"`. Other models are not served on that route.

See the [AIGROW setup guide](https://aigrow.gg/ai-api/guide) for keys and account setup.

## Flatkey

[Flatkey](https://flatkey.ai) is a prepaid AI infrastructure platform: one API key for more than 100 image, video and text models, among them Nano Banana 3, GPT Image, Seedance, Gemini and DeepSeek. Claw uses the text models, over the OpenAI-compatible Chat Completions at `https://router.flatkey.ai/v1`. The text models and their prices in USD per million tokens are public and need no key:

```bash
curl -fsS --max-time 30 https://flatkey.ai/api/models/price-index |
  jq -r '.data.items[] | select(.type == "text")
    | [.model, .per_million_tokens.input, .per_million_tokens.output] | @tsv'
```

For a live, billable prompt, create a key in the [Flatkey console](https://console.flatkey.ai/keys) (`sk-...`) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://router.flatkey.ai/v1" \
OPENAI_API_KEY="${FLATKEY_API_KEY:?Set FLATKEY_API_KEY first}" \
  claw --model "local/deepseek-v4-1-flash-1214" prompt "Reply exactly HELLO_WORLD_123"
```

Flatkey ids have no vendor prefix (`deepseek-v4-1-flash-1214`, `glm-5.4`, `kimi-k3`, `qwen4-max`). Keep `local/` in front of every one: Claw removes it before sending the request, and the id reaches Flatkey unchanged.

Claw asks for up to 64,000 output tokens on these routes. Flatkey checks that the balance covers the full answer before it runs the request and charges the real use afterwards, so a nearly empty account can get a `402` (`insufficient_user_quota`) even for a short prompt.

`GET https://router.flatkey.ai/v1/models` lists the ids your key can use. See the [Flatkey API access guide](https://docs.flatkey.ai/guides/api-access) for keys and account setup.

## DropRouter

[DropRouter](https://droprouter.com) is a prepaid API for models from several labs on one key. It passes each request to a third-party supplier that runs the model. It serves OpenAI Chat Completions at `https://droprouter.com/v1`. The model list, with context lengths and prices in USD per million tokens, is public and needs no key:

```bash
curl -fsS --max-time 30 https://droprouter.com/v1/models |
  jq -r '.data[] | select(.type == "chat")
    | [.id, .context_length, .pricing.input_per_million, .pricing.output_per_million] | @tsv'
```

For a live, billable prompt, create a key in the [DropRouter dashboard](https://droprouter.com/#api-keys) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://droprouter.com/v1" \
OPENAI_API_KEY="${DROPROUTER_API_KEY:?Set DROPROUTER_API_KEY first}" \
  claw --model "local/glm-5.4" prompt "Reply exactly HELLO_WORLD_123"
```

DropRouter ids have no vendor prefix (`glm-5.4`, `gpt-6.3-astra`, `deepseek-v4.1-flash`). Keep `local/` in front of every one: Claw removes it before sending the request, and the id reaches DropRouter unchanged.

DropRouter checks that the balance covers the longest answer Claw asks for before it runs the request, and charges the real use afterwards. A nearly empty account can get a `402` even for a short prompt.

See the [DropRouter docs](https://droprouter.com/docs) for keys and account setup.

## Ainestra Cloud

[Ainestra Cloud](https://ainestracloud.com/) is a pay-as-you-go multi-model API gateway serving Claude, GPT, Gemini, DeepSeek, GLM, Kimi, Qwen, and MiniMax from one balance. It serves OpenAI Chat Completions at `https://api.ainestracloud.com/v1`. A public pricing snapshot is available without an API key:

```bash
curl -fsS --max-time 30 https://api.ainestracloud.com/api/v1/pricing/public |
  jq -r '.data.models[]
    | [.name, .provider, .gateway_cny_per_million.input, .gateway_cny_per_million.output] | @tsv'
```

For a live, billable prompt, create a key at [Ainestra Cloud](https://ainestracloud.com/) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://api.ainestracloud.com/v1" \
OPENAI_API_KEY="${AINESTRA_API_KEY:?Set AINESTRA_API_KEY first}" \
  claw --model "local/deepseek-v4-pro" prompt "Reply exactly HELLO_WORLD_123"
```

Standard chat model ids have no vendor prefix (for example `deepseek-v4-pro`, `gpt-6.2-sol`, `claude-sonnet-5-6`, `gemini-3.8-flash`, `glm-5.3`, `kimi-k3`), and multi-group keys also accept `<route_slug>/<model>`. Keep `local/` in front of the id: Claw strips `local/` before sending the request so the model id reaches Ainestra Cloud unchanged.

`GET https://api.ainestracloud.com/v1/models` with your bearer key lists the exact ids available to that key. See the [Ainestra Cloud model catalog](https://ainestracloud.com/models/) and [Ainestra Cloud docs](https://docs.ainestracloud.com/) for setup details.

## Anubis Router

[Anubis Router](https://anubisrouter.com) is a prepaid gateway: one key for Claude, GPT, Gemini, Grok, DeepSeek, Qwen, Kimi and GLM models, and for abliterated variants of some open-weight ones. It passes each request to the lab that made the model or to a partner that hosts it. It serves OpenAI Chat Completions at `https://api.anubisrouter.com/v1`. Context lengths and rates are in the public [model catalog](https://anubisrouter.com/models). `GET /v1/models` needs a key and lists the ids that key can use:

```bash
curl -fsS --max-time 30 https://api.anubisrouter.com/v1/models \
  -H "Authorization: Bearer ${ANUBIS_ROUTER_API_KEY:?Set ANUBIS_ROUTER_API_KEY first}" |
  jq -r '.data[].id'
```

For a live, billable prompt, create a key in the [Anubis Router console](https://anubisrouter.com/console/keys) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://api.anubisrouter.com/v1" \
OPENAI_API_KEY="${ANUBIS_ROUTER_API_KEY:?Set ANUBIS_ROUTER_API_KEY first}" \
  claw --model "local/deepseek/deepseek-v4.1-flash" prompt "Reply exactly HELLO_WORLD_123"
```

Anubis Router ids are `lab/model` pairs (`deepseek/deepseek-v4.1-flash`, `anthropic/claude-haiku-5.5`, `qwen/qwen4-35b-abliterated`). Keep `local/` in front of every one: Claw removes it before sending the request, and the id goes out unchanged. Without it, an `anthropic/` id picks the native Anthropic route and a `qwen/` id the DashScope one.

Claw asks for up to 64,000 output tokens on these routes, or 32,000 when the id contains `opus`. Anubis Router sets aside the cost of the longest answer before it runs the request and charges the real use afterwards, so a nearly empty account can get a `402` (`insufficient_credits`) even for a short prompt.

See the [Anubis Router docs](https://anubisrouter.com/docs) for keys, limits and errors.

## Voight

[Voight](https://voight.xyz) is a prepaid API for open and commercial models from Qwen, Z.ai, Google, Mistral, Meta and OpenAI (open-weight) on one key. It serves OpenAI Chat Completions at `https://gateway.voight.xyz/v1`. The model list, with context lengths, output limits and prices in USD per million tokens, is public and needs no key:

```bash
curl -fsS --max-time 30 https://gateway.voight.xyz/v1/models |
  jq -r 'def usd: tonumber * 1e9 | round / 1000;
    .data[] | [.id, .context_length, .max_output_tokens,
      (.pricing.prompt | usd), (.pricing.completion | usd)] | @tsv'
```

For a live, billable prompt, create a key in the [Voight dashboard](https://dashboard.voight.xyz/keys) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://gateway.voight.xyz/v1" \
OPENAI_API_KEY="${VOIGHT_API_KEY:?Set VOIGHT_API_KEY first}" \
  claw --model "local/z-ai/glm-5.3-flash" prompt "Reply exactly HELLO_WORLD_123"
```

Voight ids are vendor-prefixed (`z-ai/glm-5.3-flash`, `qwen/qwen4-35b-a3b`, `google/gemini-3.8-flash`). Keep `local/` in front of every one: Claw removes it before sending the request, and the catalog id reaches Voight unchanged. Without it, `qwen/` ids would take the DashScope route.

When Claw asks for more output tokens than a model can write, Voight lowers the request to the model's limit (`max_output_tokens` in the list above) instead of rejecting it. It checks that the balance covers that longest answer before it runs the request, and charges the real use afterwards, so a nearly empty account can get a `402` even for a short prompt.

See the [Voight docs](https://docs.voight.xyz/gateway/quickstart) for keys and account setup.

## GMI Cloud

[GMI Cloud](https://www.gmicloud.ai) serves OpenAI-compatible chat completions and a model list at `https://api.gmi-serving.com/v1` with bearer keys. See the [GMI Cloud LLM API reference](https://docs.gmicloud.ai/inference-engine/api-reference/llm-api-reference) for keys and account setup.

```bash
OPENAI_BASE_URL="https://api.gmi-serving.com/v1" \
OPENAI_API_KEY="${GMI_CLOUD_API_KEY:?Set GMI_CLOUD_API_KEY first}" \
  claw --model "local/deepseek-ai/DeepSeek-V4-Flash" prompt "Reply exactly HELLO_WORLD_123"
```

GMI Cloud ids are vendor-prefixed (`deepseek-ai/DeepSeek-V4-Flash`). Keep `local/` in front of every one: Claw removes it before sending the request, and the catalog id reaches GMI Cloud unchanged (without it, `deepseek-ai/` ids could take another provider route).

The GMI Cloud model pages list a maximum of 16,384 output tokens for the models they name, while Claw asks for up to 64,000 by default. Set `plugins.maxOutputTokens` (for example `16384`) in `.claw/settings.local.json` to fit the model's output allowance:

```json
{
  "plugins": {
    "maxOutputTokens": 16384
  }
}
```

## HaryAI

[HaryAI](https://haryai.com/en) is a hosted, pay-as-you-go API for chat, image and video models from DeepSeek, Anthropic, OpenAI, Moonshot AI and MiniMax. It serves OpenAI Chat Completions at `https://api.haryai.com/v1`. `GET /v1/models` needs a key and lists the models that key can use; `model_type` separates the chat models from the image, video and audio ones:

```bash
curl -fsS --max-time 30 https://api.haryai.com/v1/models \
  -H "Authorization: Bearer ${HARYAI_API_KEY:?Set HARYAI_API_KEY first}" |
  jq -r '.data[] | select(.model_type == "text") | [.id, .display_name, .contextTokens] | @tsv'
```

For a live, billable prompt, create a key on the [HaryAI account page](https://haryai.com/en/dashboard) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://api.haryai.com/v1" \
OPENAI_API_KEY="${HARYAI_API_KEY:?Set HARYAI_API_KEY first}" \
  claw --model "local/deepseek-flash" prompt "Reply exactly HELLO_WORLD_123"
```

HaryAI ids have no vendor prefix (`deepseek-flash`, `kimi-k3.1-pro`, `claude-sonnet-5-6`). Keep `local/` in front of every one: Claw removes it before sending the request, and the id reaches HaryAI unchanged.

The account is prepaid: a request that costs more than the balance gets a `402` with code `insufficient_user_quota`. See the [HaryAI API docs](https://haryai.com/en/docs/api) for the model table and error codes.

## CodingPass

[CodingPass](https://codingpass.ai) is a monthly coding plan for models from Anthropic, OpenAI, Google, DeepSeek, Moonshot AI, Zhipu, MiniMax, Alibaba and others on one key. Usage is metered against the plan's allowance at each lab's official API prices. It serves OpenAI Chat Completions and Responses at `https://codingpass.ai/v1`, and the Anthropic Messages API at `https://codingpass.ai`. `GET /v1/models` needs a key and lists the models that key's plan includes, with context and output limits:

```bash
curl -fsS --max-time 30 https://codingpass.ai/v1/models \
  -H "Authorization: Bearer ${CODINGPASS_API_KEY:?Set CODINGPASS_API_KEY first}" |
  jq -r '.data[] | [.id, .context_length, .max_output_tokens] | @tsv'
```

For a live prompt that counts against your allowance, create a key on the [CodingPass Keys page](https://codingpass.ai/app/keys) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://codingpass.ai/v1" \
OPENAI_API_KEY="${CODINGPASS_API_KEY:?Set CODINGPASS_API_KEY first}" \
  claw --model "local/deepseek-v4.1-flash" prompt "Reply exactly HELLO_WORLD_123"
```

CodingPass ids have no vendor prefix (`deepseek-v4.1-flash`, `glm-5.3-flash`, `gpt-6-luna`, `claude-sonnet-5-6`). Keep `local/` in front of every one on this route: Claw removes it before sending the request, and the id reaches CodingPass unchanged.

Claude models can also use Claw's Anthropic route. Pass the key as `ANTHROPIC_AUTH_TOKEN` (sent as a bearer token), not `ANTHROPIC_API_KEY`, and leave `/v1` off the base URL:

```bash
ANTHROPIC_BASE_URL="https://codingpass.ai" \
ANTHROPIC_AUTH_TOKEN="${CODINGPASS_API_KEY:?Set CODINGPASS_API_KEY first}" \
  claw --model "claude-sonnet-5-6" prompt "Reply exactly HELLO_WORLD_123"
```

There is no overage charge. When a 5-hour, weekly or monthly cap is reached, requests return `429` with the reset time in the message and a `retry-after` header; `GET /v1/quota` with the same key shows what is left. A model outside the key's plan returns `404` with the message `Model '<id>' not found in your plan`. See the [CodingPass docs](https://codingpass.ai/docs) for every error code.

## OakLM

[OakLM](https://oaklm.com) is a hosted API for DeepSeek, GLM, Kimi, Qwen and other models, paid with prepaid credit or a 30-day plan. It serves OpenAI Chat Completions at `https://api.oaklm.com/v1`. `GET /v1/models` needs a key and lists the models that can answer now, with their context lengths:

```bash
curl -fsS --max-time 30 https://api.oaklm.com/v1/models \
  -H "Authorization: Bearer ${OAKLM_API_KEY:?Set OAKLM_API_KEY first}" |
  jq -r '.data[] | [.id, .context_length] | @tsv'
```

For a live, billable prompt, create a key in the [OakLM console](https://oaklm.com/docs) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://api.oaklm.com/v1" \
OPENAI_API_KEY="${OAKLM_API_KEY:?Set OAKLM_API_KEY first}" \
  claw --model "local/deepseek-v4.1-flash-1214" prompt "Reply exactly HELLO_WORLD_123"
```

OakLM ids have no vendor prefix (`deepseek-v4.1-flash-1214`, `glm-5.3`). Keep `local/` in front of every one: Claw removes it before sending the request, and the id reaches OakLM unchanged.

Claw asks for up to 64,000 output tokens by default. OakLM accepts that and ends the reply at the model's own limit, which is 16,384 tokens for `deepseek-v4.1-flash-1214`. The models read text only. A request without enough credit gets a `402`. See the [OakLM quickstart](https://oaklm.com/docs) for the limits of each model.

## Nodecode

For [Cyber v1](https://nodecode.ai/cyber), set `NODECODE_API_KEY` from the [keys page](https://nodecode.ai/account/keys). This example makes one billable prompt without changing the OpenAI settings for later commands:

```bash
OPENAI_BASE_URL="https://api.nodecode.ai/v1" \
OPENAI_API_KEY="${NODECODE_API_KEY:?Set NODECODE_API_KEY first}" \
  claw --model "local/nodecode-cyber-v1" prompt "Reply exactly HELLO_WORLD_123"
```

Keep `local/` in the Claw command. It selects Chat Completions even with Anthropic credentials set. Claw removes the prefix and sends `nodecode-cyber-v1` to [Nodecode](https://nodecode.ai/docs/cyber).

## SUPERTOKEN

[SUPERTOKEN](https://supertoken.id) is a prepaid AI API gateway: one OpenAI-compatible API key for prepaid API credits, paid once with no subscription and no auto-billing. It is an API-credit service, not a crypto or NFT product. Set `OPENAI_BASE_URL` to `https://api.supertoken.id/v1` and `OPENAI_API_KEY` to your SUPERTOKEN key.

```bash
export SUPERTOKEN_API_KEY=your-supertoken-key
export OPENAI_BASE_URL="https://api.supertoken.id/v1"
export OPENAI_API_KEY="$SUPERTOKEN_API_KEY"
claw --model "local/st/GLM-5.3-Flash" prompt "Reply exactly HELLO_WORLD_123"
```

SUPERTOKEN ids are prefixed (`st/GLM-5.3-Flash`). Put `local/` in front of every one: the hatch selects the OpenAI-compatible transport and is removed, so the catalog id goes out unchanged.

The model list needs your key and shows the ids that key can call:

```bash
curl -sS "https://api.supertoken.id/v1/models" \
  -H "Authorization: Bearer $OPENAI_API_KEY" | jq -r '.data[].id'
```

See [SUPERTOKEN](https://supertoken.id) for keys and account setup.

## AI API (aiapi.network)

[AI API (aiapi.network)](https://aiapi.network) is a hosted API for models from several labs, paid from prepaid credit. It serves OpenAI Chat Completions at `https://api.aiapi.network/v1`. `GET /v1/models` needs a key and lists the models that key can use; `type` separates the text models from the others:

```bash
curl -fsS --max-time 30 https://api.aiapi.network/v1/models \
  -H "Authorization: Bearer ${AIAPI_NETWORK_API_KEY:?Set AIAPI_NETWORK_API_KEY first}" |
  jq -r '.data[] | select(.type == "text") | [.id, .context_length, .max_output_tokens] | @tsv'
```

For a live, billable prompt, create a key on the [AI API keys page](https://aiapi.network/keys) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://api.aiapi.network/v1" \
OPENAI_API_KEY="${AIAPI_NETWORK_API_KEY:?Set AIAPI_NETWORK_API_KEY first}" \
  claw --model "local/glm-5.3-flash" prompt "Reply exactly HELLO_WORLD_123"
```

AI API ids have no vendor prefix (`glm-5.3-flash`, `glm-5.4`, `gpt-6.1-terra`). Keep `local/` in front of every one: Claw removes it before sending the request, and the id reaches AI API unchanged.

Claw asks for up to 64,000 output tokens by default, and AI API sets aside the most a request could cost before it starts. A request that could cost more than the balance gets a `402` with code `insufficient_credit`; one that could pass the key's monthly limit gets a `402` with code `key_limit_reached`. See the [AI API error codes](https://docs.aiapi.network/api-reference/errors).

## Saetta AI

[Saetta AI](https://saettaai.com/code.html) is a chat and coding service with an OpenAI-compatible API at `https://saettaai.com/api/v1`. An API key comes with every paid plan; the Free plan has none. Create a key on the [account page](https://saettaai.com/account?tab=keys) and pass it to a single Claw invocation:

```bash
OPENAI_BASE_URL="https://saettaai.com/api/v1" \
OPENAI_API_KEY="${SAETTA_AI_API_KEY:?Set SAETTA_AI_API_KEY first}" \
  claw --model "local/saetta-ai" prompt "Reply exactly HELLO_WORLD_123"
```

The API has one model, `saetta-ai`. Keep `local/` in front of it: Claw removes it before sending the request.

Each request counts towards the weekly usage of the plan. When that is used up, the API answers `403` with code `week_used_up`. See the [Saetta AI API docs](https://saettaai.com/ai-docs.html).

## Local skills install from disk

Skills are discovered from Claw skill roots such as `.claw/skills/` in a workspace and `~/.claw/skills/` for user-level installs. Legacy `.codex/skills/` roots may also be scanned for compatibility, but new local Claw projects should prefer `.claw/skills/`.

A skill directory should contain a `SKILL.md` file with frontmatter:

```text
my-skill/
└── SKILL.md
```

```markdown
---
name: my-skill
description: Explain when this skill should be used.
---

# My Skill

Instructions for the agent go here.
```

Install a skill from a local path in the interactive REPL:

```text
/skills install /absolute/path/to/my-skill
/skills list
/skills my-skill
```

Or inspect skills from the direct CLI surface:

```bash
claw skills --output-format json
```

Offline install checklist:

- Install the specific skill directory, not only the repository root, unless that repository root itself contains `SKILL.md`.
- Keep the frontmatter `name` aligned with the directory name users will type.
- After installing, run `/skills list` or `claw skills --output-format json` to confirm the discovered name and source path.
- If a skill invocation fails with an HTTP/provider error, the skill may have installed correctly but the current model/provider call failed. Run `claw doctor`, verify provider credentials, and try a simple prompt smoke test before reinstalling the skill.

## Troubleshooting

| Symptom | Check |
|---|---|
| Claw still asks for Anthropic credentials | Use an explicit OpenAI-compatible model route or remove unrelated Anthropic env vars during local smoke tests. |
| `model not found` from local server | Use the exact model ID exposed by Ollama/llama.cpp/vLLM. |
| Plain prompt works but tools fail | Confirm the model/server supports OpenAI-compatible tool calls and response shapes. |
| Skill says installed but `/skills <name>` fails | Check `/skills list` for the discovered name and source; verify provider credentials separately with `claw doctor`. |
| A local docs/log file contains secrets | Redact it before using `@path` file context or attaching it to an issue. |
| `404 Repository Not Found` from huggingface.co when running `claw` | The `--model` value isn't a full Hugging Face repo ID. Use the exact `id` field from `curl $OPENAI_BASE_URL/models`, not a bare model name. |
| mlx-lm output includes a trailing `<|im_end|>`, or generation runs long | Unfixed mlx-lm bug ([#973](https://github.com/ml-explore/mlx-lm/issues/973), closed without a merge). Set `eos_token_id` in the cached `generation_config.json` (or `config.json`) to the real end-of-turn token. |
