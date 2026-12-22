# 12. API and AI agents

Everything the app does is also available to programs.

## REST API

`weave serve` (or the desktop app) answers at `http://127.0.0.1:7878/api/v1/`.
The main calls:

| Call | Does |
| --- | --- |
| `GET /scenarios`, `GET /scenarios/{name}` | List and read scenarios |
| `PUT /scenarios/{name}` | Check and save a scenario |
| `GET /steps` | Every step type with its help and params |
| `POST /runs` | Start a run: `{"scenario": "shop/login", "inputs": {...}, "jobs": [...], "concurrency": 3}` |
| `GET /runs/{id}` | Status and per-job results |
| `POST /runs/{id}/pause`, `/resume`, `/stop`, `/cancel` | Steer a run |
| `GET /events` | Live updates as server-sent events |

The full list is in the main README, and `GET /api/v1/openapi.json`
describes every call in OpenAPI format (tools like Swagger UI or Postman
can import it).

## Reaching Weave from another computer

1. Make an API key. On the **API keys** page, enter a name, tick what it
   may do (read, run, write, profileAdmin, admin) and press **Create key**. Copy the key
   right away: it is shown only once. On the command line:
   `weave key create laptop --scopes read,run,write`.
2. Start Weave so other computers can reach it, with HTTPS:
   `weave serve --addr 0.0.0.0:7878 --tls-cert cert.pem --tls-key key.pem`.
   Without a certificate, use it only on a private network (such as
   Tailscale), because anyone who sees a key can use it.
3. Programs send `Authorization: Bearer <key>`. When you open the editor in
   a browser, it asks for the key once and remembers it.

<!-- screenshot: the API keys page right after a key was made -->

Weave refuses to listen on the network without a key or `--token`. A
revoked key stops working at once.

## MCP: letting an AI agent use Weave

MCP is the standard way for AI assistants (Claude and others) to use
tools. Weave serves MCP at `http://127.0.0.1:7878/mcp`, or over stdio with
`weave mcp`. An agent can then list and write scenarios, look up step types,
start runs and read results, open a live browser session and try steps one
by one while reading the page, and save what worked as a scenario. After
that the scenario runs without the agent.

Call `get_capabilities` first to check the running version and permissions.
With read access, open `weave://docs/guide/README.md` for this build’s
guide. Each page uses its Markdown filename, for example
`weave://docs/guide/04-targets.md`. If the server lists the
`weave-workflow` prompt, it also provides the workflow as a Markdown
resource at `weave://docs/skill`.

Use `list_step_types` for a short description of each step. For example,
call `get_step_help` with `{"type":"page.evaluate"}` to see how to save a
JavaScript result with `into`. The same response is available at
`GET /api/v1/steps/page.evaluate`. Read `weave://steps` for the detailed
catalogue. Step examples reference neighbouring steps by ID. Adjust those
IDs when adding an example to your scenario.

Each tool answers with structured JSON, and an agent with a key sees
only the tools that key allows: a read-only key can look but not change or
run anything.

To connect Claude on another computer, give it the address
`https://your-host:7878/mcp` and a key. In Claude's connector settings
(Add custom connector) you can put the key in the address:
`https://your-host:7878/mcp?key=wv_...`. The README lists the other ways
(Claude Code, the `mcp-remote` bridge).

On the same computer no key is needed. Example for Claude Desktop
(`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "weave": {
      "command": "/path/to/weave",
      "args": ["mcp", "--scenarios-dir", "/Users/you/Weave/scenarios",
               "--out", "/Users/you/Weave/out", "--profiles-dir", "/Users/you/Weave/profiles"]
    }
  }
}
```

## Calling other MCP servers from a scenario

The **ext.mcpCall** step uses a tool of another MCP server: give its
address (`url`) and key (`token`, best as `{{secret:name}}`), the `tool`
name and its `arguments`. The answer lands in the variable `mcp` (or the
one named in `into`): `mcp.json` holds the result, `mcp.text` the text.
Set `op` to `list` to see which tools a server has.

## Command line

| Command | Does |
| --- | --- |
| `weave validate file.scenario.json` | Check a scenario |
| `weave run file.scenario.json -i email=a@b.c --headed` | One job |
| `weave batch file.scenario.json --csv rows.csv -j 5` | Many jobs |
| `weave profile create / list / show` | Profiles |
| `weave secret set name` | Store a secret (asks for the value) |
| `weave serve` | The API, MCP and the editor in a web browser |
| `weave key create name --scopes read,run` | Make an API key (`key list`, `key rm id`) |

`weave --help` and `weave <command> --help` list every option.
