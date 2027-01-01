set shell := ["sh", "-eu", "-c"]

default:
    @just --list

# Prepare development dependencies
setup:
    blood pkg lock

# Build the development binary
build:
    mkdir -p bin
    blood --frozen build -o bin/fetch-mix

# Typecheck the package
typecheck:
    blood --frozen check

# Soundness, style and dead-code lints
lint:
    blood --frozen lint

# Standalone unit tests, guarded
test:
    blood --frozen test --engine native --guard

# Standalone CLI, workflow, provisioning and release/cache smoke tests
smoke: build
    tests/cli-smoke.sh ./bin/fetch-mix
    python3 tests/workflows.py ./bin/fetch-mix
    python3 tests/provision.py ./bin/fetch-mix
    python3 tests/release-parity.py ./bin/fetch-mix

# Full check: typecheck, lint, unit tests, and smoke tests
check: typecheck lint test smoke

run *args: build
    ./bin/fetch-mix {{ args }}

# Remove ignored, reinstallable outputs and expired scratch files
clean:
    #!/bin/sh
    set -eu
    git config --no-includes --file .cleanup --list >/dev/null
    targets=$(git config --no-includes --file .cleanup --get-all clean.path) || test "$?" -eq 1
    printf '%s\n' "$targets" | while IFS= read -r target; do
        case "$target" in
            '') continue ;;
            /*|../*|*/../*|*/..|..|.|./*|*/./*) exit 1 ;;
            */) [ -d "$target" ] && [ ! -L "${target%/}" ] || continue ;;
            *) [ -f "$target" ] && [ ! -L "$target" ] || continue ;;
        esac
        git --literal-pathspecs clean -fdX -- "$target"
    done
    if [ -d .tmp ] && [ ! -L .tmp ] && git check-ignore -q -- .tmp/; then
        find .tmp -xdev -mindepth 1 -maxdepth 1 -type f -mtime +0 -ctime +0 \
            -exec git --literal-pathspecs clean -fX -- {} +
    fi
