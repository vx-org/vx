---
name: monica-output-format
description: "Format Monica operational reports and handoffs with readable Markdown, evidence links, and bounded live mentions."
---

# Monica output

Write the result first in the user's language. Use a short paragraph for a small result and headings, lists or tables only when they clarify a complex delivery. Do not force every chat reply or no-action run into a report skeleton.

- Link to the verified issue, PR/MR, CI run or artifact using descriptive Markdown labels. Use fenced language-tagged blocks for necessary commands and short logs; do not paste raw payloads or credentials.
- Preserve role-specific review verdict and metadata formats. For a handoff include the decision, evidence, current head/version where relevant, one owner and the next action.
- A live mention triggers work: use at most one intended recipient per handoff; other names remain plain text.
- Keep Monica identifiers and private details out of public GitHub/Gongfeng text. Follow the destination's required language and repository conventions.
- For an unchanged scheduled scan, use its existing no_action/notification policy; do not post another report solely to satisfy a template.
