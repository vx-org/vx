---
layout: home
title: vx — Universal Development Tool Manager
description: Run 166 Starlark-defined runtimes, declarative vx.toml project environments, and MCP / AI agent workflows through one transparent Rust CLI.

hero:
  name: vx
  text: Universal Development Tool Manager
  tagline: One command to rule them all — zero manual PATH setup, declarative vx.toml environments, and 166 Starlark Providers
  image:
    src: /logo.svg
    alt: vx
  actions:
    - theme: brand
      text: Get Started
      link: /guide/getting-started
    - theme: alt
      text: CLI Reference
      link: /cli/overview
    - theme: alt
      text: View on GitHub
      link: https://github.com/vx-org/vx

features:
  - title: Zero Configuration
    details: Works out of the box with no manual PATH wiring. Prefix familiar commands with vx.
  - title: Auto-Installation
    details: Resolves, downloads, and verifies runtimes automatically on first use.
  - title: Version Management
    details: Pin project toolchains in vx.toml and lock reproducible versions with vx.lock.
  - title: AI Agent & MCP Ready
    details: Replace npx and uvx in MCP configs with vx; supports --json, --output-format toon, and llms.txt.
  - title: Cross-Platform Rust Core
    details: Fast native binary for Windows, macOS, and Linux (x86_64 and aarch64).
  - title: 166 Starlark Providers
    details: Declarative provider.star definitions let teams add custom runtimes without recompiling vx.
---

## The Problem We Solve

Every new project or AI coding session usually starts with repetitive toolchain setup:

- Installing Node.js and npm/pnpm for frontend and MCP servers
- Setting up Python and `uv` for automation scripts
- Managing Go, Rust, CMake, and CLI utilities across Windows, macOS, and Linux
- Resolving version drift and `PATH` conflicts across developer machines and CI

## Our Solution

Prefix the commands you already know with `vx` — runtimes install on demand and run in an isolated environment:

```bash
# Instead of manually installing each toolchain:
npx create-react-app my-app     # Requires Node.js setup
uvx ruff check .                # Requires Python/uv setup
go run main.go                  # Requires Go installation

# Prefix with vx using the same arguments:
vx npx create-react-app my-app  # Auto-installs Node.js if needed
vx uvx ruff check .             # Auto-installs uv if needed
vx go run main.go               # Auto-installs Go if needed
```

## Quick Install

::: code-group

```bash [Linux/macOS]
curl -fsSL https://raw.githubusercontent.com/vx-org/vx/main/install.sh | bash
```

```powershell [Windows]
powershell -c "irm https://raw.githubusercontent.com/vx-org/vx/main/install.ps1 | iex"
```

:::

## For AI Agents & MCP Clients

Use `vx` directly in MCP server definitions so agents do not stall on missing runtimes:

```json
{
  "mcpServers": {
    "example-server": {
      "command": "vx",
      "args": ["npx", "-y", "@example/mcp-server@latest"]
    }
  }
}
```

- Machine-readable documentation index: [`/llms.txt`](https://vx-org.github.io/vx/llms.txt) · [`/llms-full.txt`](https://vx-org.github.io/vx/llms-full.txt)
- Agent rules & skills: [`AGENTS.md`](https://github.com/vx-org/vx/blob/main/AGENTS.md) · [`skills/`](https://github.com/vx-org/vx/tree/main/skills)

## VX Organization Ecosystem

- [`vx-org/vx`](https://github.com/vx-org/vx) — Core CLI, resolver, project environments, and 166 Starlark Providers
- [`vx-org/rez-next`](https://github.com/vx-org/rez-next) — Rust implementation of common Rez workflows and `rez-next-runtime` SDK (pre-1.0, curated compatibility)
- [`vx-org/vx-rez-adapter`](https://github.com/vx-org/vx-rez-adapter) — Rust bridge integrating VX with `rez-next-runtime`
- [`vx-org/vx-rez-packages`](https://github.com/vx-org/vx-rez-packages) — Shared schema-v1 Rez bundle builder and release workflow
- [`vx-org/mirrors`](https://github.com/vx-org/mirrors) — Permanent GitHub Releases binary archive for 130 VX provider tools
