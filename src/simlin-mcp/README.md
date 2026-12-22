# @simlin/mcp

MCP (Model Context Protocol) server for [Simlin](https://simlin.com), a system dynamics modeling tool. This server lets AI assistants read, run, analyze, test and edit stock-and-flow simulation models.

## Setup

### Claude Code

```sh
claude mcp add simlin npx @simlin/mcp@latest
```

### Claude Desktop

Add to your Claude Desktop config (`~/Library/Application Support/Claude/claude_desktop_config.json` on macOS, `%APPDATA%\Claude\claude_desktop_config.json` on Windows):

```json
{
  "mcpServers": {
    "simlin": {
      "command": "npx",
      "args": ["@simlin/mcp@latest"]
    }
  }
}
```

### Other MCP clients

Any MCP-compatible client can run the server over stdio:

```sh
npx @simlin/mcp@latest
```

## Tools

| Tool | Description |
|------|-------------|
| `read_model` | Outline a model: its variables, equations, units and problems |
| `read_variables` | Read a few variables in detail |
| `find_variables` | Find variables by part of a name or a description |
| `run_experiment` | Run a what-if experiment on a copy of the model |
| `read_behavior` | Summarize what variables did in a run |
| `list_runs` | List the experiments so far |
| `analyze_loops` | Find the feedback loops that drove a run, and when |
| `run_tests` | Test a model: units, extreme conditions, integration error, sensitivity |
| `edit_model` | Edit a model and write it to its file |
| `verify_findings` | Check the evidence for claims about a model |
| `create_model` | Make a file with an empty model |

The server keeps an assistant's work on a file, such as the runs of its experiments, for as long as it runs.
An edit rewrites the file at once, so keep models under version control.

### Supported file formats

Every format is read and written in place.
What Simlin does not keep of a file's model and diagram, and what a format cannot hold of a model, is reported to the assistant as `fileWarnings`.
Comments, and settings and fields that Simlin does not know, are not kept either and are not reported.

| Format                  | Extensions                |
|-------------------------|---------------------------|
| XMILE                   | `.stmx`, `.xmile`, `.xml` |
| JSON (Simlin and SD-AI) | `.sd.json`, `.json`       |
| Vensim                  | `.mdl`                    |

## Skill resources

The PyPI package is `pysimlin`:

```sh
pip install pysimlin
```

Imported in Python as `simlin`:

```python
import simlin

model = simlin.load("population.stmx")
run = model.run()
print(run.results["population"].iloc[-1])
```

The server also exposes skill resources around how to use the Python library:

- `simlin://skills/pysimlin-basics` -- Loading models, simulation, DataFrame access
- `simlin://skills/scenario-analysis` -- Parameter sweeps and intervention analysis
- `simlin://skills/loop-dominance` -- Feedback loop analysis and visualization
- `simlin://skills/vensim-equation-syntax` -- Vensim-to-XMILE function mapping

## Verifying the build

After making changes to `simlin-mcp`, exercise the rebuilt binary against a real MCP host before publishing. The smoke test below uses the official [MCP Inspector](https://github.com/modelcontextprotocol/inspector) and a fixture from this repository's `test/test-models/`.

1. Build the release binary:

    ```sh
    cargo build -p simlin-mcp --release
    ```

2. Launch Inspector against the binary. It opens a browser tab speaking to the server over stdio:

    ```sh
    npx @modelcontextprotocol/inspector ./target/release/simlin-mcp
    ```

3. In Inspector's left pane, click **Connect**. Verify the `initialize` exchange shows:

    - `protocolVersion: "2025-11-25"`
    - `serverInfo.name: "simlin-mcp"`
    - `capabilities.tools` and `capabilities.resources` both present

4. Switch to the **Tools** tab and click **List Tools**. You should see the eleven tools listed above.

5. Select `read_model` and call it with the absolute path to the teacup fixture, e.g.:

    ```json
    { "projectPath": "/absolute/path/to/simlin/test/test-models/samples/teacup/teacup.xmile" }
    ```

    The response should include both a `content` array (one text item with the JSON outline) and a `structuredContent` field carrying the same payload as a JSON object. A call that a tool refuses sets `isError: true` and gives the reason in the same two places.

6. Switch to the **Resources** tab and click **List Resources**. Verify all four URIs appear:

    - `simlin://skills/pysimlin-basics`
    - `simlin://skills/scenario-analysis`
    - `simlin://skills/loop-dominance`
    - `simlin://skills/vensim-equation-syntax`

    Click each entry and confirm the body is non-empty markdown. The `pysimlin-basics` resource must contain the version from `pysimlin.version` -- if it still shows `{PYSIMLIN_VERSION}`, `build.rs` did not run.

If any step fails, the failure points to a specific layer: step 3 means rmcp's stdio handshake is broken, step 4 means the tool list in `src/tools.rs` is wrong, step 5 means a tool's wire shape regressed, and step 6 means the resources `Vec` passed to `SimlinMcpServer::new` was built incorrectly.

## License

Apache-2.0
