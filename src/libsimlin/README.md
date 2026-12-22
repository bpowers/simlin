# libsimlin

A C-compatible FFI interface to the Simlin system dynamics simulation engine, providing language-agnostic access to simulation capabilities through WebAssembly.


## Overview

libsimlin exposes the core Simlin simulation engine through a stable C ABI, enabling integration with any programming language that can call C functions or execute WebAssembly modules.
This allows system dynamics models to be simulated in environments beyond the web browser, including server-side applications written in languages other than Rust.


## Architecture

The library exposes one major component:

1. **Rust FFI Layer** (`src/lib.rs`): Wraps the simlin-engine with C-compatible exports


## Core Capabilities

### Project Management
- Load system dynamics projects from protobuf format
- Reference counting for safe memory management across FFI boundaries
- Support for multi-model projects with module interconnections

### Simulation Control
- Step-by-step or full simulation execution
- Real-time variable value access and modification during simulation
- Configurable time bounds and step sizes
- Reset simulations to initial conditions

### Data Access
- Query variable names and counts
- Get/set values by variable name or offset
- Retrieve complete time series data for any variable
- Access simulation metadata (step count, current time)

### Loop Analysis (LTM)
- Detect and analyze feedback loops in models
- Classify loops as reinforcing or balancing
- Calculate relative loop strength scores
- Identify variables participating in each loop

## API Overview

The C API exposes approximately 25 functions with the `simlin_` prefix, see [simlin.h](./simlin.h) for details.
Some major components are: 

### Project Operations
- `simlin_project_open_protobuf`: Load a project from protobuf bytes
- `simlin_project_open_json`: Load a project from JSON
- `simlin_project_open_xmile`: Load a project from XMILE/STMX
- `simlin_project_open_vensim`: Load a project from Vensim MDL
- `simlin_project_serialize_protobuf`: Serialize a project to protobuf bytes
- `simlin_project_serialize_json`: Serialize a project to JSON
- `simlin_project_serialize_xmile`: Serialize a project to XMILE/STMX
- `simlin_project_serialize_mdl`: Serialize a project to Vensim MDL (lossiness warnings on a side channel)
- `simlin_project_save_into`: Save a project into the XMILE/STMX or Vensim MDL file it was opened from, which changes only where the project was edited
- `simlin_project_replace_contents`: Replace a project's contents in place from another project (live model handles observe the new contents)
- `simlin_project_ref/unref`: Reference counting

### Simulation Operations
- `simlin_sim_new`: Create a simulation from a model
- `simlin_sim_run_to`: Run simulation to a specific time
- `simlin_sim_run_to_end`: Complete the simulation
- `simlin_sim_reset`: Reset to initial conditions

### Data Operations
- `simlin_sim_get_value`: Get current variable value
- `simlin_sim_set_value`: Modify variable value
- `simlin_sim_get_series`: Retrieve complete time series
- `simlin_sim_get_var_names`: List all variables

### Analysis Operations
- `simlin_analyze_get_loops`: The feedback loops that a model's equations make
- `simlin_analyze_get_loops_runtime`: The loops of a run, with the scores of each and when each led
- `simlin_analyze_get_links`: The links between variables, with the scores that a run gives them

### Memory Management
- `simlin_malloc/free`: WebAssembly memory allocation
- `simlin_free_string`: Free C strings returned by API
- `simlin_free_loops`: Clean up loop analysis results

## Error Handling

A function that can fail takes an `out_error`, which it sets to a `SimlinError` when it does: `simlin_error_get_code` has its code, of the engine's `ErrorCode` enum, and `simlin_error_get_message` says what is wrong.
Free it with `simlin_error_free`.
`simlin_error_str` describes a code by itself.
Common codes include:

- `NoError` (0): Success
- `DoesNotExist`: Variable or model not found
- `CircularDependency`: Model contains algebraic loops
- `NotSimulatable`: Model cannot be simulated in current state
- `BadSimSpecs`: Invalid simulation parameters


## Memory Safety

The library uses reference counting to ensure memory safety across the FFI boundary. Always:
- Call `unref` functions when done with objects
- Free strings returned by the API using `simlin_free_string`
- Free loop analysis results using `simlin_free_loops`


### Variable Name Resolution

The engine uses canonicalized names internally (lowercase, spaces → underscores). The FFI layer handles canonicalization automatically, but be aware that:
- `"Infectious"` and `"infectious"` resolve to the same variable (variable names are case-insensitive)
- Use `simlin_sim_get_var_names()` to see the exact names the engine recognizes
