---
created_on: 2026-10-14 08:47
last_modified: 2026-12-16 05:38
status: current
---

# Setup

## External tools

Mix verifies fetch-track >=1.4.0, yt-dlp >=2024.08.01, and ffmpeg >=4.4. Fetch-track additionally requires ffprobe >=4.4 for probing audio. YouTube comment extraction passes `--js-runtimes node` to yt-dlp, so Node must be installed. A tool on PATH that meets the minimum version takes precedence. Otherwise Mix uses the managed copy in `$XDG_DATA_HOME/fetch-mix/bin`, default `~/.local/share/fetch-mix/bin` (LOCALAPPDATA fallback on Windows). Child processes receive a PATH that resolves tools the same way. When an outdated managed copy would shadow a satisfying global one in that PATH, a real run fails as unsatisfied until `fetch-mix dependencies update` replaces the managed copy.

`fetch-mix dependencies install` uses native release installation for fetch-track, the unpacked yt-dlp release build, and the operating system's package manager for ffmpeg. The unpacked yt-dlp build runs from its own folder in the managed directory and writes nothing to the system temporary directory. Updates download the latest fetch-track and yt-dlp releases again and use the package manager for ffmpeg. Install/update operations may require privileges. Web dry runs and candidate lists need no tools. A YouTube dry run invokes the same yt-dlp as a download, from PATH or the managed directory, and installs nothing.

## AI providers

The commands below describe the Rust CLI. The [Blood port](../../../blood/README.md#optional-ai-extraction)
uses the same provider IDs and environment settings. It caches raw source
data and can parse YouTube comments locally.

Auto selection takes the first provider with a nonempty configuration variable in this order. Explicit `--llm-model` overrides every model below. OLLAMA_MODEL and LITELLM_MODEL override only their respective defaults. Values are inspected for presence; provider inspection does not make an API request or prove credentials work.

| ID / display name | Default model | Configuration |
| --- | --- | --- |
| ollama / Ollama (Local) | llama3.2 | OLLAMA_HOST, then OLLAMA_URL, with or without scheme or /v1; default http://localhost:11434; optional OLLAMA_MODEL |
| litellm / LiteLLM (Proxy) | gemini-2.5-flash | LITELLM_BASE_URL, LITELLM_URL, LITELLM_API_BASE; default http://localhost:4000; optional LITELLM_API_KEY or LITELLM_KEY, LITELLM_MODEL |
| gemini / Google Gemini | gemini-2.5-flash | GEMINI_API_KEY |
| openai / OpenAI | gpt-4o-mini | OPENAI_API_KEY |
| anthropic / Anthropic Claude | claude-3-5-haiku-latest | ANTHROPIC_API_KEY |
| openrouter / OpenRouter | google/gemini-2.5-flash | OPENROUTER_API_KEY |
| deepseek / DeepSeek | deepseek-chat | DEEPSEEK_API_KEY |
| groq / Groq | llama-3.3-70b-versatile | GROQ_API_KEY |
| custom / Custom OpenAI-Compat | gpt-4o-mini | OPENAI_BASE_URL; optional OPENAI_API_KEY |

Local endpoints require HTTP(S). Explicit local provider selection can use its default endpoint even when auto-detection finds no configuration. Web extraction can use deterministic parsing without AI. YouTube comments fetch at most 200 top-level comments, rank candidate tracklists by likes, and use a structured AI response to choose/extract tracks; cached extraction avoids that call.

## Release sources

Managed fetch-track and `self upgrade` use GitHub Releases of `alexgorbatchev/fetch-track-cli` and `alexgorbatchev/fetch-mix-cli`. Override a source, for example with a local test channel, by setting all three of its variables:

| Purpose | Variables |
| --- | --- |
| Install/update fetch-track | FETCH_TRACK_RUST_RELEASE_BASE_URL, FETCH_TRACK_RUST_RELEASE_OWNER, FETCH_TRACK_RUST_RELEASE_REPO |
| Update this executable | FETCH_MIX_RUST_RELEASE_BASE_URL, FETCH_MIX_RUST_RELEASE_OWNER, FETCH_MIX_RUST_RELEASE_REPO |

BASE_URL requires HTTPS; loopback HTTP is accepted for local testing. URL credentials, query, and fragment are rejected. OWNER and REPO are single ASCII alphanumeric/period/underscore/hyphen names other than `.` or `..`. Partial configuration fails validation.

Release discovery uses `/OWNER/REPO/releases/latest` redirect tags. Downloads use `/OWNER/REPO/releases/download/TAG/PREFIX_VERSION_OS_ARCH.tar.gz` (zip on Windows), trying repository prefix then binary prefix. OS is linux, darwin or windows; ARCH is amd64 or arm64. The archive must contain the matching regular executable. Installation stages and replaces the executable atomically. Self-update skips current or older versions.

## Environment

XDG_CACHE_HOME (or the platform cache directory) holds caches unless FETCH_MIX_DEV selects `.tmp/`; XDG_DATA_HOME holds managed tools. AI API keys are passed to the provider clients and never appear in metadata output.
