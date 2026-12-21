# AI usage policy

What may reach the coding agents and their model provider, and who decides the exceptions. Short on purpose: fill the blanks, keep it current, and change `.teamwright/config.yml` with it — the kit enforces what is in the config, not what is in this file.

## Data that may enter an agent's context

| Class | Allowed | How |
|---|---|---|
| Source code, tests, docs of this repository | yes | — |
| Configuration without secrets (`*.example`) | yes | — |
| Secrets: keys, tokens, passwords, `.env` | **no** | `sensitive_paths` (enforced: `scripts/hooks/sensitive-guard.sh`) |
| Production data, dumps, customer records | **no** | `sensitive_paths`; test data is synthetic |
| Personal data in logs or fixtures | <yes / no / masked> | <how it is masked> |
| <other class> | <yes / no> | <how> |

`sensitive_paths` in `.teamwright/config.yml` (default: `.env`, `.env.*`, keys and certificates, `*.sql.gz`, `*.dump`, `dumps/**`, `secrets/**`; a name ending in `.example`, `.sample`, `.template` or `.dist` stays readable). An agent's Read, Grep and the paths named in its shell commands are refused; a program that opens a file itself, such as a test, is not seen.

## Providers and where they run

- Model provider and region: <e.g. Anthropic API, region …; or a cloud provider's endpoint>. Every provider `llm:` in `.teamwright/config.yml` selects for the contour is named here (the doctor checks it), with what may reach it
- Who holds the keys and where: <the owner's machine, the CI runner's secret store>

## MCP servers

Only the servers in `mcp_allow` (`.teamwright/config.yml`) belong in `.mcp.json`: an MCP server runs outside any sandbox and its answers are model input. Session start and `/teamwright:status` (the doctor) report a server that is not listed. Each server here: name, what it reads, who maintains it, the version it is pinned to.

| Server | Reads | Maintained by | Version |
|---|---|---|---|
| <name> | <what> | <who> | <pinned version> |

## Exceptions

Who approves an exception: <the owner>. Each one goes into `docs/decisions.md` with its reason and end date.
