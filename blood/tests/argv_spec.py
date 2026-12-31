import shutil
# No case may reach a network service, so both binaries run with networking denied where possible.
WRAP = [shutil.which("sandbox-exec"), "-p", "(version 1)(allow default)(deny network*)"] if shutil.which("sandbox-exec") else []
COMMANDS = [["youtube"], ["yt"], ["ai"], ["providers"], ["models"], ["ai", "list"], ["ai", "ls"], ["ai", "inspect"], ["ai", "show"], ["ai", "get"],
            ["dependencies"], ["deps"], ["dependencies", "verify"], ["deps", "check"], ["deps", "status"], ["dependencies", "install"],
            ["deps", "add"], ["deps", "get"], ["dependencies", "update"], ["deps", "upgrade"], ["self"], ["self", "upgrade"],
            ["skill"], ["skill", "install"], ["completion"]]
# `--auto-install` is left out: without tools it would download releases.
FLAGS = ["--help", "-h", "--version", "--json", "-v", "--verbose", "-i", "--interactive", "--list-candidates", "--candidate-url", "-o", "--out-dir",
         "--dry-run", "--no-cache", "--skip-verify", "--skip-metadata", "-s", "--sources", "-p", "--llm-provider", "-m", "--llm-model",
         "--progress-target", "--progress-socket", "--json=1", "--sources=", "--jso", "-x", "-V", "-vv", "-ox", "-iv"]
WORDS = ["a", "b", "", "-", "--", "x y", "youtube", "dQw4w9WgXcQ", "openai", "Ollama", "auto", "nope", "stdout", "stderr", "fd://2",
         "unix:///nope", "tcp://x", "https://example.invalid/a", "ftp://x/y", "ffmpeg", "yt-dlp", "fetch-track"]
FIXED = [a.split(" ") for a in [
    "ai help", "ai help help", "help ai help", "ai help list", "dependencies help", "dependencies help nope", "deps help install", "skill help",
    "self help", "help help ai", "help ai inspect", "help deps add", "a youtube", "-- youtube", "--json", "--json youtube", "--json ai",
    "ai inspect openai", "ai inspect openai --json", "ai inspect nope", "ai inspect nope --json", "ai inspect --json", "ai list --json",
    "--dry-run a", "--dry-run --json a", "--list-candidates a", "--list-candidates youtube", "--list-candidates https://example.invalid/a",
    "--candidate-url x a", "--candidate-url ftp://x/y --json a", "--sources x a", "--sources x --json a", "-p nope a", "-p nope --json a",
    "-p openai a", "--progress-target x a", "--progress-target x --json a", "--progress-socket /nope a", "youtube x", "youtube x --json",
    "youtube dQw4w9WgXcQ --list-candidates", "--dry-run youtube dQw4w9WgXcQ", "youtube --interactive x", "youtube --version x",
    "--version youtube x", "--version --bogus", "--bogus --version", "--version completion bash", "completion bash --version", "-h extra",
    "skill --bogus", "skill install", "a", "a b", "--json a", "dependencies install nope", "dependencies install nope --json",
    "dependencies verify --json", "self upgrade --json", "-o x a", "-o= a", "youtube", "youtube --json",
]]

def DELIBERATE(port):
    """There is no Blood release channel to upgrade from, and release downloads go through curl,
    which these cases leave off PATH."""
    return any(b"without a Blood release channel" in text or b"curl is required to download releases" in text
               for text in port[1:3])
