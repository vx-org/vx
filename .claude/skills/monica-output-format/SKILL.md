---
name: monica-output-format
description: Standard Markdown output contract for Monica issue comments, autopilot patrol reports, handoffs, and chat replies. Use for every user-visible automation output — links, images, code blocks, tables, and structured sections.
user-invocable: false
---

# Monica Output Format

Use this skill whenever writing Monica issue comments, autopilot run summaries, inspection reports, handoffs, RFCs, or chat replies. Monica renders Markdown; inconsistent formatting breaks scanability and link click-through.

## Hard Rules

1. **Always valid Markdown** — headings, lists, tables, fenced code blocks, links, images. No HTML, no bare URLs for important references.
2. **Descriptive links** — `[PR #1727](https://github.com/...)`, `[CI run](https://...)`, `[MUL-42](mention://issue/<uuid>)`. Never paste long naked URLs in prose.
3. **Images** — `![short alt text](https://...)` for external screenshots; Monica attachments use platform attachment syntax when available. Include alt text; one image per finding when evidence matters.
4. **Code blocks** — fence with language tag. Commands: `powershell` or `bash`. Logs/snippets: `text`. JSON evidence: `json`. One block per distinct snippet; do not inline multi-line dumps.
5. **Mentions** — side-effecting only: `[@Name](mention://agent/<id>)` or `mention://member/...`. Plain names in prose when not triggering.
6. **Compact** — bullets/tables over paragraph walls. No raw CLI JSON, webhook payloads, or full logs in comments; link or summarize.
7. **Public-safe** — GitHub-facing text stays English and public-safe; Monica carries internal detail.

## Default Report Skeleton

Use this structure for patrol, autopilot, and handoff comments unless a role skill defines a narrower template (e.g. code review findings-first):

```markdown
## 结论
One-line outcome: done / no_action_* / blocked / routed.

## 状态
| 项 | 值 |
|---|---|
| Owner | … |
| Repo/PR | … |
| Phase | … |

## 证据
- Bullet facts with **file/line**, CI check name, or metadata key when relevant.

## Links
- [PR #N](url) — why this link matters
- [CI run](url) — check context

## 下一步
Single owner + one action. At most **one** live `mention://` when routing.
```

For `no_action_*` runs, still use the skeleton; set **结论** to the no_action reason and omit empty sections.

## Section Cheat Sheet

| Content | Format |
|---|---|
| Status / owner / blocker | Table or bullet list |
| PR / issue / CI / docs | Markdown link with label |
| Command run | Fenced code block |
| Error/log excerpt | Fenced `text`, trimmed |
| Screenshot / diagram | `![alt](url)` |
| Priority findings | Ordered list, severity first |
| Metadata pins | Inline `` `key=value` `` in bullets |

## Anti-Patterns

- Paragraph walls without headings
- Bare `https://...` in user-visible text
- Pasting Monica issue IDs or internal routing on GitHub
- Multiple live agent mentions in one comment
- Code blocks without language tags
- Mixing HTML tags expecting render

## When To Apply

- Autopilot `run_only` completion comments
- `create_issue` descriptions and first comments
- Agent handoffs and review ACK/NACK
- Daily RFC / research output
- Chat replies when reporting investigation results

Role-specific templates (Linus review, Steve RFC) extend this skeleton; they do not replace link/code/image rules.
