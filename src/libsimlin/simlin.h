// Copyright 2025 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

#ifndef SIMLIN_ENGINE2_H
#define SIMLIN_ENGINE2_H

// Generated with cbindgen. Do not modify by hand.

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <stddef.h>
#include <stdint.h>

#define SIMLIN_VARTYPE_STOCK (1 << 0)

#define SIMLIN_VARTYPE_FLOW (1 << 1)

#define SIMLIN_VARTYPE_AUX (1 << 2)

#define SIMLIN_VARTYPE_MODULE (1 << 3)

// Loop polarity for C API.
//
// `MostlyReinforcing`/`MostlyBalancing` ("Rux"/"Bux" in the LTM literature)
// are the mixed-sign runtime polarities the engine determines when a loop has
// expressed both signs over a simulation but one dominates with high
// confidence; they are reported here verbatim rather than coalesced down to
// `Reinforcing`/`Balancing` (GH #495).  The companion
// `SimlinLoop.polarity_confidence` / `SimlinDiscoveredLoop.polarity_confidence`
// carries the `[0.0, 1.0]` confidence ratio behind the classification.
typedef enum {
  SIMLIN_LOOP_POLARITY_REINFORCING = 0,
  SIMLIN_LOOP_POLARITY_BALANCING = 1,
  SIMLIN_LOOP_POLARITY_UNDETERMINED = 2,
  // "Rux" -- mixed-sign runtime scores, predominantly reinforcing.
  SIMLIN_LOOP_POLARITY_MOSTLY_REINFORCING = 3,
  // "Bux" -- mixed-sign runtime scores, predominantly balancing.
  SIMLIN_LOOP_POLARITY_MOSTLY_BALANCING = 4,
} SimlinLoopPolarity;

// Link polarity for C API
typedef enum {
  SIMLIN_LINK_POLARITY_POSITIVE = 0,
  SIMLIN_LINK_POLARITY_NEGATIVE = 1,
  SIMLIN_LINK_POLARITY_UNKNOWN = 2,
} SimlinLinkPolarity;

// What `simlin_sim_get_ltm_mode` says of a simulation: whether its loops were
// asked for when it was made, and have scores. `Discovery` is never given: a
// list of loops says itself whether it is all of them (`SimlinLoops::complete`).
typedef enum {
  SIMLIN_LTM_MODE_DISABLED = 0,
  SIMLIN_LTM_MODE_EXHAUSTIVE = 1,
  SIMLIN_LTM_MODE_DISCOVERY = 2,
} SimlinLtmMode;

// Which part of an element a hit lands on.
typedef enum {
  // The element itself: a shape, a flow's pipe or valve, a link's line.
  SIMLIN_HIT_PART_BODY = 0,
  // A flow's sink end, or a link's arrowhead.
  SIMLIN_HIT_PART_ARROWHEAD = 1,
  // A flow's source end.
  SIMLIN_HIT_PART_SOURCE = 2,
  // The element's name label.
  SIMLIN_HIT_PART_LABEL = 3,
} SimlinHitPart;

// The tool a host's toolbar arms.
typedef enum {
  SIMLIN_TOOL_NONE = 0,
  SIMLIN_TOOL_STOCK = 1,
  SIMLIN_TOOL_FLOW = 2,
  SIMLIN_TOOL_AUX = 3,
  SIMLIN_TOOL_LINK = 4,
  SIMLIN_TOOL_MODULE = 5,
} SimlinTool;

typedef enum {
  SIMLIN_POINTER_KIND_TOUCH = 0,
  SIMLIN_POINTER_KIND_PENCIL = 1,
  SIMLIN_POINTER_KIND_MOUSE = 2,
} SimlinPointerKind;

// Error codes for the C API
typedef enum {
  // Success - no error
  SIMLIN_ERROR_CODE_NO_ERROR = 0,
  SIMLIN_ERROR_CODE_DOES_NOT_EXIST = 1,
  SIMLIN_ERROR_CODE_XML_DESERIALIZATION = 2,
  SIMLIN_ERROR_CODE_VENSIM_CONVERSION = 3,
  SIMLIN_ERROR_CODE_PROTOBUF_DECODE = 4,
  SIMLIN_ERROR_CODE_INVALID_TOKEN = 5,
  SIMLIN_ERROR_CODE_UNRECOGNIZED_EOF = 6,
  SIMLIN_ERROR_CODE_UNRECOGNIZED_TOKEN = 7,
  SIMLIN_ERROR_CODE_EXTRA_TOKEN = 8,
  SIMLIN_ERROR_CODE_UNCLOSED_COMMENT = 9,
  SIMLIN_ERROR_CODE_UNCLOSED_QUOTED_IDENT = 10,
  SIMLIN_ERROR_CODE_EXPECTED_NUMBER = 11,
  SIMLIN_ERROR_CODE_UNKNOWN_BUILTIN = 12,
  SIMLIN_ERROR_CODE_BAD_BUILTIN_ARGS = 13,
  SIMLIN_ERROR_CODE_EMPTY_EQUATION = 14,
  SIMLIN_ERROR_CODE_BAD_MODULE_INPUT_DST = 15,
  SIMLIN_ERROR_CODE_BAD_MODULE_INPUT_SRC = 16,
  SIMLIN_ERROR_CODE_NOT_SIMULATABLE = 17,
  SIMLIN_ERROR_CODE_BAD_TABLE = 18,
  SIMLIN_ERROR_CODE_BAD_SIM_SPECS = 19,
  SIMLIN_ERROR_CODE_NO_ABSOLUTE_REFERENCES = 20,
  SIMLIN_ERROR_CODE_CIRCULAR_DEPENDENCY = 21,
  SIMLIN_ERROR_CODE_ARRAYS_NOT_IMPLEMENTED = 22,
  SIMLIN_ERROR_CODE_MULTI_DIMENSIONAL_ARRAYS_NOT_IMPLEMENTED = 23,
  SIMLIN_ERROR_CODE_BAD_DIMENSION_NAME = 24,
  SIMLIN_ERROR_CODE_BAD_MODEL_NAME = 25,
  SIMLIN_ERROR_CODE_MISMATCHED_DIMENSIONS = 26,
  SIMLIN_ERROR_CODE_ARRAY_REFERENCE_NEEDS_EXPLICIT_SUBSCRIPTS = 27,
  SIMLIN_ERROR_CODE_DUPLICATE_VARIABLE = 28,
  SIMLIN_ERROR_CODE_UNKNOWN_DEPENDENCY = 29,
  SIMLIN_ERROR_CODE_VARIABLES_HAVE_ERRORS = 30,
  SIMLIN_ERROR_CODE_UNIT_DEFINITION_ERRORS = 31,
  SIMLIN_ERROR_CODE_GENERIC = 32,
  SIMLIN_ERROR_CODE_UNIT_MISMATCH = 33,
  SIMLIN_ERROR_CODE_BAD_OVERRIDE = 34,
  SIMLIN_ERROR_CODE_NO_APP_IN_UNITS = 35,
  SIMLIN_ERROR_CODE_NO_SUBSCRIPT_IN_UNITS = 36,
  SIMLIN_ERROR_CODE_NO_IF_IN_UNITS = 37,
  SIMLIN_ERROR_CODE_NO_UNARY_OP_IN_UNITS = 38,
  SIMLIN_ERROR_CODE_BAD_BINARY_OP_IN_UNITS = 39,
  SIMLIN_ERROR_CODE_NO_CONST_IN_UNITS = 40,
  SIMLIN_ERROR_CODE_EXPECTED_INTEGER = 41,
  SIMLIN_ERROR_CODE_EXPECTED_INTEGER_ONE = 42,
  SIMLIN_ERROR_CODE_DUPLICATE_UNIT = 43,
  SIMLIN_ERROR_CODE_EXPECTED_MODULE = 44,
  SIMLIN_ERROR_CODE_EXPECTED_IDENT = 45,
  // The entry point stopped for an edit that was waiting for it and kept
  // nothing: made again once the edit is made, it answers. A host's read of a
  // tool session's run (`simlin_tool_session_get_run`) reports it, where no
  // such run is `DoesNotExist`.
  SIMLIN_ERROR_CODE_INTERRUPTED = 46,
} SimlinErrorCode;

// Error kind categorizing where in the project the error originates.
typedef enum {
  SIMLIN_ERROR_KIND_PROJECT = 0,
  SIMLIN_ERROR_KIND_MODEL = 1,
  SIMLIN_ERROR_KIND_VARIABLE = 2,
  SIMLIN_ERROR_KIND_UNITS = 3,
  SIMLIN_ERROR_KIND_SIMULATION = 4,
} SimlinErrorKind;

// Unit error kind for distinguishing types of unit-related errors.
typedef enum {
  // Not a unit error
  SIMLIN_UNIT_ERROR_KIND_NOT_APPLICABLE = 0,
  // Syntax error in unit string definition
  SIMLIN_UNIT_ERROR_KIND_DEFINITION = 1,
  // Dimensional analysis mismatch
  SIMLIN_UNIT_ERROR_KIND_CONSISTENCY = 2,
  // Inference error spanning multiple variables
  SIMLIN_UNIT_ERROR_KIND_INFERENCE = 3,
} SimlinUnitErrorKind;

// Severity of an error detail. Distinguishes hard errors (the model cannot be
// simulated, or a value is wrong) from advisory warnings (the model is still
// usable, e.g. the LTM auto-flip-to-discovery advisory). Defaults to `Error`
// so the common case (compile/parse/unit errors) keeps its meaning; the LTM
// diagnostic pipeline marks its advisories `Warning` so callers (pysimlin's
// `check()`, the TS engine) can present them without claiming the model is
// broken.
typedef enum {
  SIMLIN_ERROR_SEVERITY_ERROR = 0,
  SIMLIN_ERROR_SEVERITY_WARNING = 1,
} SimlinErrorSeverity;

// For a detail about a subscript that runs off a dimension, which end it
// runs off: before the first element, or past the last. `None` for every
// other detail. With `SimlinErrorDetail::read_past_dimension` and
// `element_name`, a host says the problem in its model's own words ("there
// is no Age before Young") rather than repeating `details`.
typedef enum {
  SIMLIN_READ_PAST_NONE = 0,
  SIMLIN_READ_PAST_BEFORE_FIRST = 1,
  SIMLIN_READ_PAST_AFTER_LAST = 2,
} SimlinReadPast;

// JSON format specifier for C API
typedef enum {
  SIMLIN_JSON_FORMAT_NATIVE = 0,
  SIMLIN_JSON_FORMAT_SDAI = 1,
} SimlinJsonFormat;

// The format `simlin_project_check_save` checks a save in.
typedef enum {
  SIMLIN_SAVE_FORMAT_MDL = 0,
  SIMLIN_SAVE_FORMAT_XMILE = 1,
  SIMLIN_SAVE_FORMAT_JSON = 2,
  SIMLIN_SAVE_FORMAT_JSON_SDAI = 3,
  SIMLIN_SAVE_FORMAT_PROTOBUF = 4,
} SimlinSaveFormat;

// A live drag over the view as it was when the drag began.
typedef struct SimlinGesture SimlinGesture;

// One agent's work on one model: the evidence ids it has been given, what it
// last read, and the runs it made (`simlin_tools::Session`), over the
// model it was made for.
typedef struct SimlinToolSession SimlinToolSession;

// A single feedback loop
typedef struct {
  char *id;
  char **variables;
  uintptr_t var_count;
  SimlinLoopPolarity polarity;
  // The name that the model gives the loop (`SetLoopName`), or NULL.
  char *name;
  // How much of what the loop did was of one sign, from 0 to 1. Of a model that
  // was not run it is 1 where the sign is known and 0 where it is not.
  double polarity_confidence;
  // Its place in `SimlinLoops.partitions`, or -1 for a loop that passes no stock
  // of the model. It is of this one result: the names of a partition's stocks
  // are what two results have in common.
  int32_t partition;
} SimlinLoop;

// Stocks that feed each other. A loop's share is of what went on in its own
// partition, so only the loops of one partition compare.
typedef struct {
  // The names of the stocks, each element of an array by itself, in order
  // (`stock_count` of them).
  char **stocks;
  uintptr_t stock_count;
  // How many of the listed loops are in it.
  uintptr_t loop_count;
} SimlinDiscoveredPartition;

// A time over which the same loops led in a partition: the fewest whose shares
// have one sign and come to half of what went on there. Partitions follow each
// other in the order of their loops (GH #998).
typedef struct {
  // Start time of this period.
  double start;
  // End time of this period.
  double end;
  // The ids of the loops that led (`dominant_loop_count` of them).
  char **dominant_loops;
  uintptr_t dominant_loop_count;
  // Their share together, over the period.
  double combined_score;
  // Its place in the partitions of the same result, or -1 for a loop that is in
  // none.
  int32_t partition;
} SimlinDominantPeriod;

// List of loops returned by analysis
typedef struct {
  SimlinLoop *loops;
  uintptr_t count;
  // The partitions that the loops are in, in the order the loops first come to
  // them.
  SimlinDiscoveredPartition *partitions;
  uintptr_t partition_count;
  // Which loops led and when, partition by partition: none for the loops of a
  // model that was not run, nor in a partition where elements of an array meet
  // in a total.
  SimlinDominantPeriod *periods;
  uintptr_t period_count;
  // Whether these are all the loops there are: of the run those that acted, and
  // of a model those that its equations make. Where they are not, there were
  // too many to look at, and these are the strongest that were found of a run
  // or the shortest of a model.
  bool complete;
} SimlinLoops;

// Opaque model structure
typedef struct {
  uint8_t _private[0];
} SimlinModel;

// Opaque error structure returned by the API
typedef struct {
  uint8_t _private[0];
} SimlinError;

// Opaque simulation structure
typedef struct {
  uint8_t _private[0];
} SimlinSim;

// A loop of a run, with its share of what went on at every saved step.
typedef struct {
  // `r1`, `b2`, `u3`, or `r1[north]` for the loop of one element of an array
  // (`simlin_analyze_get_loops`).
  char *id;
  // The variables around the loop, each once (`var_count` of them), with their
  // elements.
  char **variables;
  uintptr_t var_count;
  SimlinLoopPolarity polarity;
  // The loop's share of all that the loops of its partition did at each saved
  // step (`importance_len` of them), from -1 to 1: below zero where it
  // counteracted change, and zero where it did nothing.
  double *importance;
  uintptr_t importance_len;
  // The name that the model gives the loop (`SetLoopName`), or NULL.
  char *name;
  // Its place in `SimlinDiscoveryResult.partitions`, or -1 for a loop that
  // passes no stock of the model.
  int32_t partition;
  // How much of what the loop did was of one sign, from 0 to 1.
  double polarity_confidence;
} SimlinDiscoveredLoop;

// The loops of one run of a model, when each led, and whether they are all of
// them.
typedef struct {
  SimlinDiscoveredLoop *loops;
  uintptr_t loop_count;
  SimlinDominantPeriod *periods;
  uintptr_t period_count;
  // The partitions that the loops are in, in the order the loops first come to
  // them.
  SimlinDiscoveredPartition *partitions;
  uintptr_t partition_count;
  // Whether the search was cut short, by `budget_ms` or by the engine's own
  // bounds: `loops` is then the strongest of those that were seen.
  bool truncated;
  // Always false: `truncated` says all there is to say.
  bool agg_recovery_truncated;
  // Whether every loop that acted in the run was seen, so that one that is not
  // listed did not matter: `loops` leaves out those that were never a
  // thousandth of what went on in their partition, and what is over a cap. False
  // where there is an `analysis_error`.
  bool enumeration_complete;
  // How many loops were a thousandth of what went on in their partition at some
  // step: more than `loop_count` where the cap left some out.
  uintptr_t retained_loops;
  // How many loops acted in the run at all, or -1 where `enumeration_complete`
  // is false.
  int64_t universe_loops;
  // Why there are no loops, where the model does not compile or does not run, or
  // NULL. Look at it first: every other field is then empty.
  char *analysis_error;
} SimlinDiscoveryResult;

// What a variable has on another, through all the ways that it has: what a model
// keeps inside itself, as a delay does, is no variable of it.
typedef struct {
  char *from;
  char *to;
  SimlinLinkPolarity polarity;
  // How much of the change of `to` the link made at each saved step
  // (`score_len` of them), or NULL where nothing was run. It is over the change
  // of `to`, so it says nothing about links to different variables: compare
  // those by `relative_score`.
  double *score;
  uintptr_t score_len;
  // That over what all the links to `to` made, from -1 to 1, or NULL where
  // `score` is.
  double *relative_score;
  uintptr_t relative_score_len;
  // How many of the links to `to` ever acted. Where it is one, `relative_score`
  // is 1 or -1 whatever the link does, and says nothing (GH #998).
  uintptr_t scored_input_count;
} SimlinLink;

// Collection of links
typedef struct {
  SimlinLink *links;
  uintptr_t count;
} SimlinLinks;

// A press, resolved by the host: where it landed (model coordinates), what it
// hit (`simlin_model_hit_test`), the armed tool, the selection before it, and
// the pointer that made it.
typedef struct {
  double x;
  double y;
  // Whether the press landed on an element; `hit_uid` and `hit_part` are
  // read only when it did.
  bool has_hit;
  int32_t hit_uid;
  SimlinHitPart hit_part;
  SimlinTool tool;
  // The selection before the press: `selection_len` uids (NULL when zero).
  const int32_t *selection;
  uintptr_t selection_len;
  // A selection modifier (Shift or Command) is held.
  bool toggle;
  SimlinPointerKind pointer;
  // How far outside a drop target the pointer may be and still land on it,
  // in model units (the host's touch slop divided by the zoom).
  double target_slop;
} SimlinPress;

// Error detail structure containing contextual information for failures.
typedef struct {
  SimlinErrorCode code;
  const char *message;
  const char *model_name;
  const char *variable_name;
  uint16_t start_offset;
  uint16_t end_offset;
  SimlinErrorKind kind;
  SimlinUnitErrorKind unit_error_kind;
  SimlinErrorSeverity severity;
  // The bare human-readable reason without the source snippet or the
  // model/variable summary line that `message` carries (e.g. "the equation
  // computes to units 'people', but the variable's specified units are
  // 'person'"), and without the code's name. Never NULL on a detail
  // libsimlin reports: when the raising site wrote no reason of its own (a
  // parse error, whose reason `message` shows as a snippet), it says what
  // the code means. Appended additively: existing field offsets are
  // unchanged.
  const char *details;
  // The element of an arrayed variable the detail is about, as its
  // canonical key (`young`; `nyc,young` for an element of two
  // dimensions), or NULL when it is about the variable as a whole. When
  // the element has an equation of its own, `start_offset..end_offset`
  // index that equation's text; otherwise they index the equation every
  // element follows. Appended additively: existing field offsets are
  // unchanged.
  const char *element_name;
  // For a subscript that runs off a dimension, the dimension, by its
  // canonical name; NULL for every other detail. Appended additively.
  const char *read_past_dimension;
  // Which end of `read_past_dimension` the subscript runs off;
  // `SIMLIN_READ_PAST_NONE` for every other detail. Appended additively.
  SimlinReadPast read_past;
  // For a reference whose dimensions disagree with those of the variable
  // reading it (`SIMLIN_ERROR_CODE_MISMATCHED_DIMENSIONS`), the variable
  // the reference reads, by its canonical name; NULL for every other
  // detail. `variable_name` is the reader, and `start_offset..end_offset`
  // the reference in its equation (both 0 for a read no equation spells:
  // a stock's flow, a module's input). Appended additively.
  const char *mismatched_read_variable;
  // The read variable's dimensions the reader has no element of, by their
  // canonical names, comma-separated as `element_name` is: what splitting
  // the reader would give it, or what reading one value from the variable
  // would remove. NULL when the reference instead subscripts the variable
  // on more dimensions than it has, and for every other detail. Appended
  // additively.
  const char *mismatched_read_dimensions;
} SimlinErrorDetail;

// Opaque project structure
typedef struct {
  uint8_t _private[0];
} SimlinProject;

// Opaque standalone results structure (e.g. an imported VDF file)
typedef struct {
  uint8_t _private[0];
} SimlinResults;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Get the feedback loops that a model's equations make.
//
// No simulation is needed. A loop has the sign that its equations settle whatever
// comes of a run: a constant counts by its value, and of what else changes only
// what its own equation says. Where they do not settle it, as where a stock is
// multiplied by another, it is Undetermined, with a confidence of 0, and a run
// says what it was. The loops that the elements of an array have alike are one, by
// the names of its variables without their elements. There are no periods.
//
// An id is a letter and a number, `r1` or `b2`. The number is the loop's own, here
// and in every run of the model, and the letter is what the loop is here, or was
// in a run: reinforcing, balancing or undetermined. Only where all of a model's
// loops can be listed do they have numbers of their own: one with more has the
// shortest of them here, `s1`, `s2` and so on, with `complete` unset, and the
// loops of each run of it are numbered by how much they mattered in that run.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - The returned SimlinLoops must be freed with simlin_free_loops
SimlinLoops *simlin_analyze_get_loops(SimlinModel *model, SimlinError **out_error);

// Get the feedback loops of what a simulation has run so far, with the sign each
// showed and the periods over which each led.
//
// The most important loops come first, and last those of the model that never
// acted in this run. A loop that showed both signs is MostlyReinforcing or
// MostlyBalancing where at least 0.99 of what it did was of one, and
// Undetermined otherwise. In a run in which no stock moves no loop acts, and
// every loop has the sign that its equations give it.
//
// `periods` says which loops led and when, partition by partition. There are none
// in a partition where elements of an array meet in a total: each element's loop
// is then a small part of what limits them all, and none of them leads.
//
// The loops are those of the model as it was when the simulation was made,
// whatever has been changed in the project since.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim that has been run.
// - The returned SimlinLoops must be freed with simlin_free_loops.
SimlinLoops *simlin_analyze_get_loops_runtime(SimlinSim *sim, SimlinError **out_error);

// Frees a SimlinLoops structure
//
// # Safety
// - `loops` must be a valid pointer returned by simlin_analyze_get_loops
void simlin_free_loops(SimlinLoops *loops);

// Run a model as it is and return the loops of the run (with the share of each
// at every saved step), the periods over which each led, and whether they are
// all of them, as one `SimlinDiscoveryResult`.
//
// The loop of each element of an array is one of its own, `r1[north]`, in the
// partition of the stocks that feed each other with it. Only where elements meet
// in a total are their loops one, without periods.
//
// `budget_ms` bounds the time spent looking; `0` is no bound but the engine's
// own. When it runs out `truncated` is set and the loops are the strongest of
// those that were seen.
//
// A model that does not run gives a result with no loops and `analysis_error`.
//
// # Safety
// - `model` must be a valid pointer to a `SimlinModel`.
// - The returned `SimlinDiscoveryResult` must be freed with
//   `simlin_free_discovery_result`.
SimlinDiscoveryResult *simlin_analyze_discover_loops(SimlinModel *model,
                                                     uint64_t budget_ms,
                                                     SimlinError **out_error);

// Frees a `SimlinDiscoveryResult` returned by `simlin_analyze_discover_loops`.
//
// # Safety
// - `result` must be a valid pointer returned by `simlin_analyze_discover_loops`
//   (or NULL, in which case this is a no-op).
void simlin_free_discovery_result(SimlinDiscoveryResult *result);

// Gets the links between a model's variables, with the score of each at every
// step that the simulation has saved so far; before it has run, the sign of each
// alone.
//
// A link that goes through a `SMTH1`, a macro or a sum inside an equation is one
// link, from the variable that goes in to the one whose equation it is. A
// module's variables are named with it (`hares·births`).
//
// `include_internal` has no effect: what a function is made of inside is nobody's
// variable.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - The returned SimlinLinks must be freed with simlin_free_links
SimlinLinks *simlin_analyze_get_links(SimlinSim *sim,
                                      bool include_internal,
                                      SimlinError **out_error);

// Reports whether a simulation's loops have scores.
//
// `Exhaustive` for one that was made with `enable_ltm`, and `Disabled` for one
// that was not and for a model with a conveyor or a queue, whose loops have none.
// Nothing depends on it: the loops of any simulation can be asked for.
//
// On a NULL `sim` the function reports the error through `out_error` and
// returns `Disabled`.
//
// # Safety
// - `sim` must be a valid pointer to a `SimlinSim`.
SimlinLtmMode simlin_sim_get_ltm_mode(SimlinSim *sim, SimlinError **out_error);

// Gets the links between a model's variables with their scores, as
// `simlin_analyze_get_links` does, of a run that a WebAssembly module made.
//
// The run is made again from the numbers in the slab, and refused where it does
// not come to what the slab has: the model has to be as it was when the module was
// compiled, and a value that was set while the module ran can only be told where
// every step is saved.
//
// # Safety
// - `model` must be a valid pointer to a `SimlinModel`.
// - `slab_ptr` must be a non-NULL pointer to `slab_len` valid bytes, the rows
//   that were saved so far; the buffer is read but not retained.
// - `layout_ptr` must be a non-NULL pointer to `layout_len` valid bytes
//   produced by `WasmLayout::serialize` (i.e. the `out_layout` buffer of
//   `simlin_model_compile_to_wasm`).
// - The returned `SimlinLinks` must be freed with `simlin_free_links`.
SimlinLinks *simlin_analyze_links_from_wasm_results(SimlinModel *model,
                                                    const uint8_t *slab_ptr,
                                                    uintptr_t slab_len,
                                                    const uint8_t *layout_ptr,
                                                    uintptr_t layout_len,
                                                    bool include_internal,
                                                    SimlinError **out_error);

// Frees a SimlinLinks structure
//
// # Safety
// - `links` must be valid pointer returned by simlin_analyze_get_links
void simlin_free_links(SimlinLinks *links);

// Gets the share of a loop at each step that a WebAssembly module saved, as
// `simlin_analyze_get_relative_loop_score` does of a simulation; how the run is
// had from the module is as in `simlin_analyze_links_from_wasm_results`.
//
// # Safety
// - `model`, `slab_ptr` and `layout_ptr` are as for
//   `simlin_analyze_links_from_wasm_results`.
// - `loop_id` must be a valid null-terminated C string.
// - `results_ptr` must point to a writable array of at least `len` doubles.
// - `out_written` must be a writable `*mut usize`.
// - `out_error` may be null or a writable `**mut SimlinError`.
void simlin_analyze_rel_loop_score_from_wasm_results(SimlinModel *model,
                                                     const uint8_t *slab_ptr,
                                                     uintptr_t slab_len,
                                                     const uint8_t *layout_ptr,
                                                     uintptr_t layout_len,
                                                     const char *loop_id,
                                                     double *results_ptr,
                                                     uintptr_t len,
                                                     uintptr_t *out_written,
                                                     SimlinError **out_error);

// Gets the share of a loop at each step that a simulation has saved so far: its
// score over the sum of the sizes of the scores of every loop of its partition,
// from -1 to 1. A loop alone in its partition has a share of one whatever it
// does, and `simlin_analyze_get_loop_score` says more of it.
//
// A loop that the elements of an array have alike is by its id, `r1`, what those
// of all elements are together, or where the elements do not feed each other the
// mean of what each is, and by its element, `r1[Boston]` or `r1[Boston, 2]`, the
// one of that element.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim that has been run
// - `loop_id` must be a valid C string
// - `results` must be a valid pointer to an array of at least `len` doubles
void simlin_analyze_get_relative_loop_score(SimlinSim *sim,
                                            const char *loop_id,
                                            double *results_ptr,
                                            uintptr_t len,
                                            uintptr_t *out_written,
                                            SimlinError **out_error);

// `simlin_analyze_get_relative_loop_score` by another name.
//
// # Safety
// As for `simlin_analyze_get_relative_loop_score`.
void simlin_analyze_get_rel_loop_score(SimlinSim *sim,
                                       const char *loop_id,
                                       double *results_ptr,
                                       uintptr_t len,
                                       uintptr_t *out_written,
                                       SimlinError **out_error);

// Gets the score of a loop at each step that a simulation has saved so far: the
// product of the scores of its links, before it is made a share of its
// partition. Loops are named as for `simlin_analyze_get_relative_loop_score`, and
// a step at which a score is not defined is NaN.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim that has been run
// - `loop_id` must be a valid C string
// - `results_ptr` must be a valid pointer to an array of at least `len` doubles
// - `out_written` must be a writable `*mut usize`
// - `out_error` may be null or a writable `**mut SimlinError`
void simlin_analyze_get_loop_score(SimlinSim *sim,
                                   const char *loop_id,
                                   double *results_ptr,
                                   uintptr_t len,
                                   uintptr_t *out_written,
                                   SimlinError **out_error);

// Get how many loops an id stands for: one, or as many as the elements of an
// array have alike, each of which can be asked for by its element
// (`r1[Boston]`). The simulation need not have run.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - `loop_id` must be a valid null-terminated C string
// - `out_element_count` must be a valid pointer to a usize
// - `out_error` may be null or a valid pointer to a SimlinError pointer
void simlin_analyze_get_loop_element_count(SimlinSim *sim,
                                           const char *loop_id,
                                           uintptr_t *out_element_count,
                                           SimlinError **out_error);

// The element and part of the model's diagram that `(x, y)` (model
// coordinates) lands on, decided in `simlin_edit::editing::HitIndex`'s tiers:
// a body firmly holding the point, else an end handle within reach, else a
// label holding the point, else the nearest drawing within `tolerance` model
// units (the host's touch slop divided by the zoom). Writes `*out_hit = false`
// when nothing drawn is within reach. Refuses a model with no stock-and-flow
// view with `DoesNotExist`, as every editing entry point does.
//
// The view's index is built by the first hit test after the project changes
// and reused until it changes again (`ProjectContents`), so a hover at display
// rate costs in proportion to what is near the point. A hit test locks the
// project's datamodel, as the planners do, so while an edit holds the project
// it waits and answers from the contents the edit leaves: the contents a press
// is then planned against.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `out_hit`, `out_uid` and `out_part` must be valid, non-null pointers
// - `out_error` may be null
void simlin_model_hit_test(SimlinModel *model,
                           double x,
                           double y,
                           double tolerance,
                           bool *out_hit,
                           int32_t *out_uid,
                           SimlinHitPart *out_part,
                           SimlinError **out_error);

// Plan a tap. Writes a JSON object to a buffer the caller frees with
// `simlin_free`: `commit` (`"none"`, `"edit"` or `"select"`), `selection` (what
// the host adopts), `handoff` (a uid whose name editor opens once the edit
// lands, or null), `details` (the tap opens the element's details), `label`
// (the edit's name for history), and `patch` (the patch to apply for an
// `"edit"`, else null).
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `press` must be a valid pointer to a SimlinPress
// - `out_buf` and `out_len` must be valid, non-null pointers
// - `out_error` may be null
void simlin_model_plan_tap(SimlinModel *model,
                           const SimlinPress *press,
                           uint8_t **out_buf,
                           uintptr_t *out_len,
                           SimlinError **out_error);

// Begin a drag. Returns the gesture, released with `simlin_gesture_unref`; or
// NULL, with `*out_error` set when the call failed and with no error when the
// press starts no drag (a finger on the empty canvas, which pans). The gesture
// plans against the view as it is now: a host that applies an edit while a
// drag is live ends the drag.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `press` must be a valid pointer to a SimlinPress
// - `out_error` may be null
SimlinGesture *simlin_gesture_begin(SimlinModel *model,
                                    const SimlinPress *press,
                                    SimlinError **out_error);

// Plan the frame with the pointer at `(x, y)` (model coordinates). Writes a
// JSON object to a buffer the gesture owns, valid until the next call on this
// gesture or its release: `kind` (the gesture, null while a press on a pipe has
// not yet moved), `commit`, `selection`, `target` (a drop target `{uid, valid}`
// to highlight, or null), `handoff`, `details`, `label`, `hidden` (uids of base
// scene elements the frame does not draw), and `elements` (scene elements, the
// `simlin_project_render_scene` contract, drawn among the base scene at their
// layers: a link's arc runs between the centers of what it connects, and the
// elements above it hide its ends).
//
// # Safety
// - `gesture` must be a valid pointer to a SimlinGesture
// - `out_buf` and `out_len` must be valid, non-null pointers
// - `out_error` may be null
void simlin_gesture_frame(SimlinGesture *gesture,
                          double x,
                          double y,
                          const uint8_t **out_buf,
                          uintptr_t *out_len,
                          SimlinError **out_error);

// Plan the release with the pointer at `(x, y)`: the frame the preview showed
// there. Writes the same JSON object as `simlin_model_plan_tap` to a buffer the
// caller frees with `simlin_free`, with `commit` `"none"` and `patch` null when
// the release changes nothing (an invalid drop, a drag back to where it
// started).
//
// # Safety
// - `gesture` must be a valid pointer to a SimlinGesture
// - `out_buf` and `out_len` must be valid, non-null pointers
// - `out_error` may be null
void simlin_gesture_commit(SimlinGesture *gesture,
                           double x,
                           double y,
                           uint8_t **out_buf,
                           uintptr_t *out_len,
                           SimlinError **out_error);

// Increment a gesture's reference count.
//
// # Safety
// - `gesture` must be a valid pointer to a SimlinGesture, or NULL
void simlin_gesture_ref(SimlinGesture *gesture);

// Decrement a gesture's reference count, releasing it at zero.
//
// # Safety
// - `gesture` must be a valid pointer to a SimlinGesture, or NULL
void simlin_gesture_unref(SimlinGesture *gesture);

// Plan moving `selection` (`selection_len` uids) by `(dx, dy)` model units,
// independent of the zoom: the frame a move-selection drag of the selection
// plans for that travel (`simlin_edit::editing::plan_move`), which a host
// plans to nudge the selection from the keyboard. Positioned elements move,
// flows follow their moved ends, a selected flow neither of whose ends moves
// slides its valve along its pipe, and a link moves only with its endpoints.
// Writes the same JSON object as `simlin_model_plan_tap` to a buffer the
// caller frees with `simlin_free`, with `kind` `"moveSelection"`, and with
// `commit` `"none"` and `patch` null when the move lands nothing: nothing
// moves (a lone link, an offset across a selected flow's straight pipe), a
// flow the move routes would break its invariants, or the offset overflows a
// coordinate.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `selection` must point to `selection_len` uids, or be NULL when it is zero
// - `out_buf` and `out_len` must be valid, non-null pointers
// - `out_error` may be null
void simlin_model_plan_move(SimlinModel *model,
                            const int32_t *selection,
                            uintptr_t selection_len,
                            double dx,
                            double dy,
                            uint8_t **out_buf,
                            uintptr_t *out_len,
                            SimlinError **out_error);

// The patch deleting `selection` (`selection_len` uids) from the model's
// diagram: the selected elements, the clouds of removed flows, the aliases of
// removed elements, every link touching a removed element, and a new cloud at
// every surviving flow end attached to a removed element; applying it deletes
// the variables and updates the stock lists. Written to a buffer the caller
// frees with `simlin_free`.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `selection` must point to `selection_len` uids, or be NULL when it is zero
// - `out_buf` and `out_len` must be valid, non-null pointers
// - `out_error` may be null
void simlin_model_plan_delete(SimlinModel *model,
                              const int32_t *selection,
                              uintptr_t selection_len,
                              uint8_t **out_buf,
                              uintptr_t *out_len,
                              SimlinError **out_error);

// The patch renaming the variable `old_name` to `new_name` (as typed, stored
// verbatim): its elements relabeled on the model's diagram when it has any --
// applying the edit then renames the variable -- else a direct rename. Written
// to a buffer the caller frees with `simlin_free`.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `old_name` and `new_name` must be valid NUL-terminated UTF-8 strings
// - `out_buf` and `out_len` must be valid, non-null pointers
// - `out_error` may be null
void simlin_model_plan_rename(SimlinModel *model,
                              const char *old_name,
                              const char *new_name,
                              uint8_t **out_buf,
                              uintptr_t *out_len,
                              SimlinError **out_error);

// simlin_error_str returns a string representation of an error code.
// The returned string must not be freed or modified.
//
// Accepts a u32 discriminant rather than an enum to safely handle invalid values
// from C/WASM callers. Returns "unknown_error" for invalid discriminants.
const char *simlin_error_str(uint32_t err);

// Returns the size of the SimlinLoop struct in bytes.
//
// Use this to validate ABI compatibility between Rust and JS/WASM consumers.
uintptr_t simlin_sizeof_loop(void);

// Returns the size of the SimlinLink struct in bytes.
//
// Use this to validate ABI compatibility between Rust and JS/WASM consumers.
uintptr_t simlin_sizeof_link(void);

// Returns the size of the SimlinErrorDetail struct in bytes.
//
// Use this to validate ABI compatibility between Rust and JS/WASM consumers.
uintptr_t simlin_sizeof_error_detail(void);

// Returns the size of a pointer on the current platform.
//
// Use this to validate ABI compatibility (expected 4 for wasm32).
uintptr_t simlin_sizeof_ptr(void);

// # Safety
//
// The pointer must have been created by a simlin function that returns a `*mut SimlinError`,
// must not be null, and must not have been freed already.
void simlin_error_free(SimlinError *err);

// # Safety
//
// The pointer must be either null or a valid `SimlinError` pointer that has not been freed.
SimlinErrorCode simlin_error_get_code(const SimlinError *err);

// # Safety
//
// The pointer must be either null or a valid `SimlinError` pointer that has not been freed.
// The returned string pointer is valid only as long as the error object is not freed.
const char *simlin_error_get_message(const SimlinError *err);

// # Safety
//
// The pointer must be either null or a valid `SimlinError` pointer that has not been freed.
uintptr_t simlin_error_get_detail_count(const SimlinError *err);

// # Safety
//
// The pointer must be either null or a valid `SimlinError` pointer that has not been freed.
// The returned array pointer is valid only as long as the error object is not freed.
const SimlinErrorDetail *simlin_error_get_details(const SimlinError *err);

// # Safety
//
// The pointer must be either null or a valid `SimlinError` pointer that has not been freed.
// The returned detail pointer is valid only as long as the error object is not freed.
const SimlinErrorDetail *simlin_error_get_detail(const SimlinError *err, uintptr_t index);

// Generate the best automatic layout for the named model and replace its
// views in-place.
//
// When `patch_json` is non-NULL, deserializes it as a JSON project patch
// and uses incremental layout (preserving existing element positions) if
// the model already has a non-empty view.  When NULL, always generates a
// full layout from scratch.
//
// Preserves the existing zoom level if the model already has a view with
// zoom > 0. Works on all targets including WASM (uses a serial fallback
// when rayon is unavailable).
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `model_name` must be a valid null-terminated UTF-8 string
// - `patch_json` may be null; when non-null must be a valid null-terminated UTF-8 JSON string
// - `out_error` may be null
void simlin_project_diagram_sync(SimlinProject *project,
                                 const char *model_name,
                                 const char *patch_json,
                                 SimlinError **out_error);

uint8_t *simlin_malloc(uintptr_t size);

// Frees memory allocated by simlin_malloc
//
// # Safety
// - `ptr` must be a valid pointer returned by simlin_malloc, or null
// - The pointer must not be used after calling this function
void simlin_free(uint8_t *ptr);

// Frees a string returned by the API
//
// # Safety
// - `s` must be a valid pointer returned by simlin API functions that return strings
void simlin_free_string(char *s);

// Compile the model to a self-contained WebAssembly module plus its layout.
//
// The emitted module exports its own linear `memory` and a `run` function
// that executes the whole simulation in one call, writing step-major result
// snapshots into a results region of its memory. This is an alternative to
// the bytecode VM intended for fast, repeated re-simulation (e.g. interactive
// parameter scrubbing): the host instantiates the module once and calls `run`
// on every change.
//
// Two buffers are returned via the malloc-return convention, each freed
// separately with `simlin_free`:
// - `out_wasm`/`out_wasm_len`: the wasm blob.
// - `out_layout`/`out_layout_len`: a self-describing, length-prefixed layout
//   buffer (all integers little-endian): `n_slots` (u64), `n_chunks` (u64),
//   `results_offset` (u64), `count` (u32), then per entry `name_len` (u32) +
//   UTF-8 name + `offset` (u64). A host strides one variable's `n_chunks`-long
//   series from the results region using `results_offset`, `n_slots`, and the
//   variable's `offset` from this map.
//
// No `SimlinSim` is required. The bytecode compiler makes the program that the
// wasm is generated from, from the whole model and nothing kept, so a host keeps
// the module for as long as the model is the same.
// Any compile or codegen failure stores a `SimlinError` and leaves both
// output buffers NULL.
//
// `ltm_enabled` and `ltm_discovery_mode` do not change the module: the loops of
// a run of it are worked out from what it saved
// (`simlin_analyze_links_from_wasm_results`). `ltm_enabled` asks for a warning
// where they have no scores, as that of `simlin_sim_new` does.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `out_wasm`, `out_wasm_len`, `out_layout`, and `out_layout_len` must be
//   valid, non-null pointers
// - `out_error` may be null
void simlin_model_compile_to_wasm(SimlinModel *model,
                                  bool ltm_enabled,
                                  bool ltm_discovery_mode,
                                  uint8_t **out_wasm,
                                  uintptr_t *out_wasm_len,
                                  uint8_t **out_layout,
                                  uintptr_t *out_layout_len,
                                  SimlinError **out_error);

// Increments the reference count of a model
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
void simlin_model_ref(SimlinModel *model);

// Decrements the reference count and frees the model if it reaches zero
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
void simlin_model_unref(SimlinModel *model);

// Returns the resolved display name of this model.
//
// The returned string is owned by the caller and must be freed with
// `simlin_free_string`.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
char *simlin_model_get_name(SimlinModel *model, SimlinError **out_error);

// Gets the number of datamodel-level variables in the model.
//
// # Parameters
// - `type_mask`: bitmask of `SIMLIN_VARTYPE_STOCK | FLOW | AUX | MODULE`. 0 means all types.
// - `filter`: canonicalized substring match. NULL or empty = no filter.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
void simlin_model_get_var_count(SimlinModel *model,
                                uint32_t type_mask,
                                const char *filter,
                                uintptr_t *out_count,
                                SimlinError **out_error);

// Gets the datamodel-level variable names from the model.
//
// # Parameters
// - `type_mask`: bitmask of `SIMLIN_VARTYPE_STOCK | FLOW | AUX | MODULE`. 0 means all types.
// - `filter`: canonicalized substring match. NULL or empty = no filter.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `result` must be a valid pointer to an array of at least `max` char pointers
// - The returned strings are owned by the caller and must be freed with simlin_free_string
void simlin_model_get_var_names(SimlinModel *model,
                                uint32_t type_mask,
                                const char *filter,
                                char **result,
                                uintptr_t max,
                                uintptr_t *out_written,
                                SimlinError **out_error);

// Gets the incoming links (dependencies) for a variable: the variables of
// this model that its equations name, with the tables they look something up
// in, or that a module is connected to. It answers for an equation in error
// too, by the names it has. A read of another model's variable through a module instance
// (`child.output`) is not a variable of this model and is not listed --
// neither the composite nor the instance; a diagram draws that link to the
// module box (`layout::rendered_dependency_ident`), this surface lists
// variables.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `var_name` must be a valid C string
// - `result` must be a valid pointer to an array of at least `max` char pointers (or null if max is 0)
// - The returned strings are owned by the caller and must be freed with simlin_free_string
//
// # Returns
// - If max == 0: returns the total number of dependencies (result can be null)
// - If max is too small: returns a negative error code
// - Otherwise: returns the number of dependencies written to result
void simlin_model_get_incoming_links(SimlinModel *model,
                                     const char *var_name,
                                     char **result,
                                     uintptr_t max,
                                     uintptr_t *out_written,
                                     SimlinError **out_error);

// Gets the links between a model's variables, with the sign of each: as
// `simlin_analyze_get_links` gives them, without scores.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - The returned SimlinLinks must be freed with simlin_free_links
SimlinLinks *simlin_model_get_links(SimlinModel *model, SimlinError **out_error);

// Gets the LaTeX representation of a variable's equation
//
// Returns the equation rendered as a LaTeX string, or NULL if the variable
// doesn't exist or has no one equation to render: a module, an array with an
// equation for each element, or a text that is no equation, such as the list
// of what a conveyor starts with.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `ident` must be a valid C string
// - The returned string must be freed with simlin_free_string
char *simlin_model_get_latex_equation(SimlinModel *model,
                                      const char *ident,
                                      SimlinError **out_error);

// Writes a variable's equations as UTF-8 JSON to a buffer the caller frees
// with `simlin_free`: each text with its parse tree, and an arrayed
// variable as the equation every element follows plus one cell per
// element, in its dimensions' declared order (`engine::equation_view`).
//
// ```json
// {"kind": "aux", "dimensions": [{"name": "Age", "elements": ["Young", "Adult"]}],
//  "every": {"text": "c[Age - 1]", "tree": {...}},
//  "cells": [{"element": ["Young"], "key": "young", "state": "own",
//             "own": {"text": "inflow", "tree": {...}}},
//            {"element": ["Adult"], "key": "adult", "state": "follows"}]}
// ```
//
// A scalar has no dimensions and no cells, its equation being `every`. A
// stock's equation is its initial value. A cell's `state` is `own` (it has
// an equation, or a lookup, of its own), `follows` (it reads `every`) or
// `missing` (it has neither); its `key` is the canonical element key a
// diagnostic's `element_name` names. A tree node has a `kind` -- `number`,
// `ref` (with `ident`, `name` as the model spells the variable, `known`,
// and an `index` per subscript: `element`, `dimension`, `all`, `subrange`,
// `range`, `position` or `expr`), `dimension`, `op`, `unary`, `if`, `call`,
// or `group` where the grouping rule needs parentheses -- and a `span`.
// A text that does not parse has a null `tree` and an `error`.
//
// Every span is a pair of UTF-8 BYTE offsets into its own `text`,
// `[start, end)`. A host whose strings are indexed in UTF-16 code units
// converts them; they differ wherever the text holds a character outside
// ASCII.
//
// `DoesNotExist` when the model has no such variable. Reads the contents
// alone (the project's lock is held only to take them), so it waits for no
// compile.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `ident` must be a valid C string
// - `out_buffer` and `out_len` must be valid pointers
void simlin_model_get_equation(SimlinModel *model,
                               const char *ident,
                               uint8_t **out_buffer,
                               uintptr_t *out_len,
                               SimlinError **out_error);

// Gets a single variable from the model as tagged JSON.
//
// Returns JSON with a `"type"` discriminator (`"stock"`, `"flow"`, `"aux"`, `"module"`).
// Caller must free the output buffer with `simlin_free`.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `var_name` must be a valid C string
// - `out_buffer` and `out_len` must be valid pointers
void simlin_model_get_var_json(SimlinModel *model,
                               const char *var_name,
                               uint8_t **out_buffer,
                               uintptr_t *out_len,
                               SimlinError **out_error);

// Gets the effective sim specs for a model as JSON.
//
// Uses model-level sim_specs if present, otherwise falls back to
// the project-level sim_specs.
// Caller must free the output buffer with `simlin_free`.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
// - `out_buffer` and `out_len` must be valid pointers
void simlin_model_get_sim_specs_json(SimlinModel *model,
                                     uint8_t **out_buffer,
                                     uintptr_t *out_len,
                                     SimlinError **out_error);

// Make the library ready: run what it has to run as it starts, and install the
// panic hook so that subsequent panics stash their message in a buffer readable
// via `simlin_get_panic_message()`.
//
// A WASM host has to call it before any other function, once after it
// instantiates the module.  A native one need not.
void simlin_init(void);

// Return the last panic message as a null-terminated C string, or null
// if no panic has been recorded.  The pointer is valid until the next
// panic or until `simlin_clear_panic_message()` is called.
//
// # Safety
// The returned pointer borrows the global buffer and must not be freed
// by the caller.
const char *simlin_get_panic_message(void);

// Clear the stored panic message.
void simlin_clear_panic_message(void);

// Applies a JSON patch to the project datamodel.
//
// A model operation that edits one field of one variable leaves the rest of
// it as it is, where an upsert replaces the variable whole:
// - `setEquation {ident, equation}`: a scalar's equation -- a STOCK's is
//   its initial value; its flows are `updateStockFlows` -- or the equation
//   every element of an arrayed variable follows, each element keeping an
//   equation of its own;
// - `setElementEquation {ident, element, equation}`: one element's own
//   equation, `element` naming it on each of the variable's dimensions in
//   order; a null `equation` returns the element to following the
//   equation every element follows;
// - `setUnits {ident, units}` and `setNotes {ident, notes}`;
// - `setLookup {ident, element?, lookup}`: the variable's lookup or one
//   element's, null removing it;
// - `setDimensions {ident, dimensions, keep?}`: the dimensions it is
//   arrayed over, in order; one added repeats it along the dimension, one
//   removed keeps the element of `keep` on it or is refused where its
//   elements differ.
//
// A project operation edits the project's dimensions, and carries the edit
// through every variable and equation over them:
// - `upsertDimension {dimension}`: adds a dimension, in the shape
//   `simlin_project_get_dimensions` gives it, or sets the elements, their
//   order, the mappings and the parent of the one of its name; an element
//   removed takes the variables' own equations there with it, and one added
//   follows the equation every element follows;
// - `renameDimension {from, to}` and `renameElement {dimension, from, to}`:
//   rename, rewriting every variable's dimensions, its own elements' keys
//   and every equation that names it, refused where a name in a subscript
//   could then mean two things;
// - `deleteDimension {name}`: refused while anything uses the dimension,
//   naming what does.
//
// `allow_errors` commits a patch whatever errors the model then has, and
// `out_collected_errors` receives them. With `allow_errors` and a NULL
// `out_collected_errors` a caller asks nothing of the model, so none of it is
// diagnosed or compiled: a host that keeps a copy of a project to draw and
// edit, and has another check it, lands an edit in the copy for the price of
// the edit. A patch that does not apply is refused into `out_error` either
// way.
//
// # Safety
// - `project` must point to a valid `SimlinProject`.
// - `patch_data` must either be null with `patch_len == 0` or reference at
//   least `patch_len` bytes containing UTF-8 JSON.
// - `out_collected_errors` and `out_error` must be valid pointers for writing
//   error details, or null, and may be set to null on success.
//
// # Thread Safety
// - This function is thread-safe for concurrent calls with the same `project` pointer.
// - The underlying `datamodel::Project` is protected by a `Mutex`.
// - Multiple threads may safely modify the same project concurrently.
// - Different projects may also be patched concurrently from different threads safely.
//
// # Ownership and Mutation
// - When `dry_run` is false, this function modifies the project in-place.
// - When `dry_run` is true, the project remains unchanged and no modifications are committed.
// - The `project` pointer remains valid and usable after this function returns.
// - The project is not consumed or moved by this operation.
//
// # Effect on live simulations
// - A `SimlinSim` created BEFORE a committed patch is a stale snapshot for
//   the `simlin_sim_*` entry points: it was compiled from the old contents
//   and keeps its results and its ability to `reset`/re-run against that
//   program.
// - The sim-bearing ANALYSIS entry points (`simlin_analyze_get_loops_runtime`,
//   `simlin_analyze_get_links`, ...) enumerate loops and links from the
//   project's CURRENT contents and read scores out of the stale sim's
//   results by loop id (the slot widths come from the sim's own snapshot),
//   so after a patch that changed the loop structure they mix old results
//   with the new model. Create and run a new sim after a patch before
//   analyzing -- the posture `simlin_project_replace_contents` documents.
void simlin_project_apply_patch(SimlinProject *project,
                                const uint8_t *patch_data,
                                uintptr_t patch_len,
                                bool dry_run,
                                bool allow_errors,
                                SimlinError **out_collected_errors,
                                SimlinError **out_error);

// Applies a JSON patch as `simlin_project_apply_patch` does, and writes what
// the patch did that the project it leaves cannot say, as UTF-8 JSON to a
// buffer the caller frees with `simlin_free`:
//
// ```json
// {"renamed": [{"model": "main", "from": "birth_rate", "to": "fertility"}],
//  "deleted": [{"model": "main", "ident": "deaths"}],
//  "created": [{"model": "main", "ident": "births"}]}
// ```
//
// The report accounts for the identity of the variables the patch touched,
// against the project before the patch and the project after it. A variable
// renamed, and one deleted while another took its name, leave the same
// names behind, so a host that follows a variable through an edit (a
// selection, a page that shows it, text being typed about it) reads here
// what happened, rather than guessing from the names:
//
// - `renamed`: the variable that was `from` before the patch is `to` after
//   it, by a `renameVariable` operation or a view edit that relabels its
//   element. A variable the patch created is never a `from`.
// - `deleted`: the variables, by their names before the patch, that no
//   longer exist after it.
// - `created`: the variables, by their names after the patch, that did not
//   exist before it.
//
// Every other variable is the same variable under the same name, so a host
// follows what it holds under a name through `renamed`, ends it if the name
// is `deleted`, and otherwise keeps it. A name deleted and then taken by
// another variable is in both `deleted` and `created` (or a `to`). A rename
// back, or a respelling (`students` to `Students`), keeps the identifier and
// is not listed; nor is a variable created and deleted within the patch. No
// name repeats within a model's list, and each list is sorted by model and
// name, canonical identifiers throughout. The report may gain keys; a reader
// ignores those it does not know.
//
// A patch committed, or one a dry run would commit, writes its report; one
// refused writes NULL with length 0 and sets `out_error` as
// `simlin_project_apply_patch` does.
//
// # Safety
// - As `simlin_project_apply_patch`, and `out_report` and `out_report_len`
//   must be valid pointers.
void simlin_project_apply_patch_reporting(SimlinProject *project,
                                          const uint8_t *patch_data,
                                          uintptr_t patch_len,
                                          bool dry_run,
                                          bool allow_errors,
                                          uint8_t **out_report,
                                          uintptr_t *out_report_len,
                                          SimlinError **out_collected_errors,
                                          SimlinError **out_error);

// Open a project from binary protobuf data
//
// Deserializes a project from Simlin's native protobuf format. This is the
// recommended format for loading previously saved projects, as it preserves
// all project data with perfect fidelity.
//
// Returns NULL and populates `out_error` on failure.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
SimlinProject *simlin_project_open_protobuf(const uint8_t *data,
                                            uintptr_t len,
                                            SimlinError **out_error);

// Open a project from JSON data
//
// Deserializes a project from JSON format. Supports two formats:
// - `SimlinJsonFormat::Native` (0): Simlin's native JSON representation
// - `SimlinJsonFormat::Sdai` (1): System Dynamics AI (SDAI) interchange format
//
// Returns NULL and populates `out_error` on failure.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes of UTF-8 JSON
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
// - `format` must be a valid discriminant (0 or 1), otherwise an error is returned
SimlinProject *simlin_project_open_json(const uint8_t *data,
                                        uintptr_t len,
                                        uint32_t format,
                                        SimlinError **out_error);

// Create a new project: what a modeler starts from, and what a host copies a
// project into.
//
// The project is named `name` (NULL for no name) and holds one model, `main`,
// with an empty stock-and-flow view -- the editing entry points refuse a
// model that has none -- simulated from time 0 to 100 with a time step of 1
// by Euler's method. It is exactly the empty project the server creates for a
// new model (`src/server/project-creation.ts`, opened from its JSON), so
// every host starts from the same project.
//
// Nothing is compiled or synced until a query needs it, so a host copies a
// project with `simlin_project_replace_contents(simlin_project_new(..), src)`
// for the price of the handle: the copy shares `src`'s datamodel.
//
// Returns NULL and populates `out_error` when `name` is not valid UTF-8.
//
// # Safety
// - `name` must be NULL or a valid NUL-terminated C string
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
SimlinProject *simlin_project_new(const char *name, SimlinError **out_error);

// Increment the reference count of a project
//
// Call this when you want to share a project handle with another component
// that will independently manage its lifetime.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
void simlin_project_ref(SimlinProject *project);

// Decrement the reference count and free the project if it reaches zero
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
void simlin_project_unref(SimlinProject *project);

// Gets the number of models in the project
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
void simlin_project_get_model_count(SimlinProject *project,
                                    uintptr_t *out_count,
                                    SimlinError **out_error);

// Gets the project's revision: a counter every change to its contents
// advances (a committed patch, a view edit, a replace, an added model, a
// diagram sync), and no read does. Two calls that return the same revision
// saw the same contents, so a host that caches anything derived from the
// project -- an agent's last read of it, a chart of its last run -- can tell
// whether that cache still describes it. The converse does not hold: a
// revision may advance without a visible change.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
void simlin_project_get_revision(SimlinProject *project,
                                 uint64_t *out_revision,
                                 SimlinError **out_error);

// Gets the project's simulation key: a number that is equal for two
// contents whose simulations are the same, read from the contents alone,
// with nothing compiled and nothing run.
//
// A host keeps the key its last run was made at and compares it after an
// edit lands: an equal key means the run still describes the model, so a
// diagram edit, a note or a unit needs no new run. Equations, the
// simulation specs, dimensions, flows and everything else the compiler
// reads are in the key; units are not, since they are checked and never
// simulated.
//
// The key never calls two different simulations the same (but for a hash
// collision), and may call one simulation by two keys: an equation
// respelled, or a variable renamed in case only, has another key. It
// compares contents within one build of the library and is not to be
// stored across launches. A tool session's runs are kept fresh by the same
// key, so its `"current"` run is always of the contents at this key.
//
// The key hashes the project's contents, which takes a few milliseconds
// for the largest models in a debug build. The project's lock is held only
// to take the contents, so the call waits for no compile and holds up no
// edit.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `out_key` must be a valid pointer
void simlin_project_get_simulation_key(SimlinProject *project,
                                       uint64_t *out_key,
                                       SimlinError **out_error);

// Writes the project's dimensions as UTF-8 JSON to a buffer the caller frees
// with `simlin_free`: an array in declaration order, each dimension in the
// shape the native project JSON gives it --
// `{"name", "elements": [...]}` for named elements in their declared order,
// `{"name", "size": n}` for an indexed dimension, with `"parent"` for an
// indexed subdimension, `"mapsTo"` for a positional mapping and
// `"mappings": [{"target", "elementMap": [{"source", "target"}]}]` for the
// rest. Names are spelled as the model writes them. A host reads here the
// dimensions it lists and the order of an arrayed variable's elements,
// without serializing the whole project.
//
// The project's lock is held only to take the contents.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `out_buffer` and `out_len` must be valid pointers
void simlin_project_get_dimensions(SimlinProject *project,
                                   uint8_t **out_buffer,
                                   uintptr_t *out_len,
                                   SimlinError **out_error);

// Gets the list of model names in the project
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `result` must be a valid pointer to an array of at least `max` char pointers
// - The returned strings are owned by the caller and must be freed with simlin_free_string
void simlin_project_get_model_names(SimlinProject *project,
                                    char **result,
                                    uintptr_t max,
                                    uintptr_t *out_written,
                                    SimlinError **out_error);

// Adds a new model to a project
//
// Creates a new empty model with the given name and adds it to the project.
// The model will have no variables initially.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `modelName` must be a valid C string
//
// # Returns
// - 0 on success
// - SimlinErrorCode::Generic if project or modelName is null or empty
// - SimlinErrorCode::DuplicateVariable if a model with that name already
//   exists; names are compared as the engine knows them, so a name differing
//   from an existing one only by case, spaces or underscores is taken, and
//   `main` is taken by an unnamed model
// - SimlinErrorCode::BadModelName if the name begins with the stdlib's
//   prefix (`stdlib⁚`), which names the stdlib's own models
//
// A refused add changes nothing, the revision included.
void simlin_project_add_model(SimlinProject *project,
                              const char *model_name,
                              SimlinError **out_error);

// Gets a model from a project by name
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `modelName` may be null (uses default model)
// - The returned model must be freed with simlin_model_unref
SimlinModel *simlin_project_get_model(SimlinProject *project,
                                      const char *model_name,
                                      SimlinError **out_error);

// Replace the contents of `dst` with the contents of `src`.
//
// `dst` shares `src`'s `datamodel::Project` rather than copying it: the two
// hold one datamodel until either is edited, and the edit copies it first, so
// neither ever sees the other's changes. A copy of a project, such as a host
// keeps for each undo step, therefore costs a reference count. `src` is only
// read (its refcount is not
// touched) and may be freed immediately afterwards.
//
// This is the in-place reload primitive: a caller that reloads a project
// from disk opens the new bytes with the matching `simlin_project_open_*`
// function into a scratch project and replaces the live project's contents
// from it, instead of building a new `SimlinProject` -- so it composes with
// every format the open functions support and never needs a per-format
// variant.
//
// # Effect on live handles
//
// A `SimlinModel` holds a pointer to its `SimlinProject` plus a model NAME,
// not a copy of the model, so:
//
// - Every existing `SimlinModel` handle on `dst` stays valid and observes
//   the NEW contents on its next call (variables, equations, sim specs,
//   diagnostics via `simlin_project_get_errors`, a fresh `simlin_sim_new`).
// - A handle whose model name is absent from the replacement is not
//   invalidated: queries through it return `BadModelName`, and a sim
//   created through it fails on its first run with `NotSimulatable` naming
//   the model (`simlin_sim_new` defers compile failures to the run, per its
//   own contract) -- until a model of that name exists again, at which point
//   the same handle works once more.
// - A `SimlinSim` created BEFORE the replace is a stale snapshot for the
//   simulation entry points (`simlin_sim_*`): it was compiled from the old
//   contents and keeps its results and its ability to `reset`/re-run against
//   that compiled program. The sim-bearing ANALYSIS entry points
//   (`simlin_analyze_get_loops_runtime`, `simlin_analyze_get_links`, ...)
//   are not snapshots: they enumerate loops/links from the project's CURRENT
//   contents and read scores out of the stale sim's results by position, so
//   after a replace they mix old results with the new model. Callers should
//   create and run a new sim after a replace before analyzing.
//
// # Locking
//
// `src`'s datamodel lock is taken alone, just long enough to share its
// datamodel, and released BEFORE `dst`'s is acquired -- so two threads
// replacing in opposite directions cannot deadlock, and `dst == src` does not
// self-deadlock. Replacing `dst`'s contents with the datamodel it already
// holds -- `dst == src`, or a copy that still shares it -- changes nothing:
// the revision stays.
//
// # Safety
// - `dst` must be a valid pointer to a SimlinProject
// - `src` must be a valid pointer to a SimlinProject
// - `out_error` may be null
void simlin_project_replace_contents(SimlinProject *dst,
                                     const SimlinProject *src,
                                     SimlinError **out_error);

// Open a project from XMILE/STMX format data
//
// Parses and imports a system dynamics model from XMILE format, the industry
// standard interchange format for system dynamics models. Also supports the
// STMX variant used by Stella. The reader does not keep everything a file can
// hold; `simlin_import_losses` reports what it leaves out of these bytes.
//
// Returns NULL and populates `out_error` on failure.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
SimlinProject *simlin_project_open_xmile(const uint8_t *data,
                                         uintptr_t len,
                                         SimlinError **out_error);

// Open a project from Vensim MDL format data
//
// Parses and imports a system dynamics model from Vensim's MDL format. The
// reader does not keep everything a file can hold; `simlin_import_losses`
// reports what it leaves out of these bytes.
//
// Returns NULL and populates `out_error` on failure.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
SimlinProject *simlin_project_open_vensim(const uint8_t *data,
                                          uintptr_t len,
                                          SimlinError **out_error);

// Report what a file holds that a project opened from it does not keep
//
// The MDL and XMILE readers do not keep everything a file can hold: a
// Vensim sketch's comments, graphs, sliders and images, and the custom
// graphs, tables and reports the file defines; an XMILE view's objects
// besides its diagram (a graph, a text box), interface pages, story mode, a
// standalone graphical function. So a save of the project, over the file or
// in any other format, leaves those out, and a host that saves needs to say
// so when the file opens. The report is of the file, whichever function
// opens it (`simlin_project_open_xmile`, `simlin_project_open_vensim`,
// `simlin_project_open_vensim_with_data`), so it is one function beside the
// opens rather than a variant of each.
//
// What it covers is what the engine's readers report
// (`simlin_formats::ImportWarning`): for MDL the sketch and the file's custom
// outputs, for XMILE what the reader skips among the variables, the views
// and the stories. A NULL report says the file loses none of those, not
// that the project holds everything the file says.
//
// `format` is the file's, as `SimlinSaveFormat` numbers them: `Mdl` (0) or
// `Xmile` (1). The engine reports on no other format, and another is
// refused with `Generic` rather than answered as if it lost nothing.
//
// `data_dir` (NULL for none; read only with the `file_io` feature) is the
// directory `simlin_project_open_vensim_with_data` is given. The MDL report
// is made as the file is converted, and the conversion fails on a GET DIRECT
// reference it cannot resolve, so a file with such references is reported
// on only with its data, exactly as it opens only with it. An XMILE report
// reads no data.
//
// Each kind of loss, in each place it occurs, is one `Warning`-severity,
// wire-`Generic`, kind-`Model` detail on the aggregate `SimlinError` stored
// in `out_collected_errors` (NULL when the file loses nothing): for MDL, one
// per kind and sketch view for what a modeler put on a view, and one per
// kind over the whole sketch for what follows from what the diagram does
// not draw (see `simlin_formats::mdl::parse_mdl_with_warnings`). `message` is
// `"MDL import: <reason>"` or `"XMILE import: <reason>"` and `details` the
// bare reason, such as `29 comments on view 'View 1' are not kept, such as
// 'The World3 Model'` or `2 sliders on interface page 1 are not kept:
// 'Birth Rate' and 'Population'`. The aggregate's own message is for a host
// to show where a row per place would be too many: each detail that changes
// how the model runs, whole (an integration method Simlin does not have),
// then the losses by kind over the whole file: `29 comments, 3 graphs, and 7
// sliders in this file are not kept`. The report describes the file as it was read, and no
// project keeps it, so a host that shows it holds it itself.
//
// A file that does not read populates `out_error`, as the open of it does,
// with `out_collected_errors` NULL.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes
// - `data_dir` may be null; when non-null it must point to `data_dir_len`
//   bytes of valid UTF-8 representing a directory path
// - `out_collected_errors` must be a valid pointer
// - `out_error` may be null
void simlin_import_losses(uint32_t format,
                          const uint8_t *data,
                          uintptr_t len,
                          const uint8_t *data_dir,
                          uintptr_t data_dir_len,
                          SimlinError **out_collected_errors,
                          SimlinError **out_error);

// Open a Vensim MDL model with external data file support.
//
// When `data_dir` is non-null and the `file_io` feature is enabled, a
// `FilesystemDataProvider` is created using that directory as the base path
// for resolving relative data file references. When `data_dir` is null,
// a `NullDataProvider` is used (any GET DIRECT DATA references will error).
//
// Returns NULL and populates `out_error` on failure.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes of UTF-8 MDL text
// - `data_dir` may be null; when non-null it must point to `data_dir_len` bytes
//   of valid UTF-8 representing a directory path
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
SimlinProject *simlin_project_open_vensim_with_data(const uint8_t *data,
                                                    uintptr_t len,
                                                    const uint8_t *data_dir,
                                                    uintptr_t data_dir_len,
                                                    SimlinError **out_error);

// Open a project from systems format data
//
// Parses and translates a system dynamics model from the systems format
// (`.txt` line-oriented notation). Returns NULL and populates `out_error`
// on failure.
//
// # Safety
// - `data` must be a valid pointer to at least `len` bytes
// - `out_error` may be null
// - The returned project must be freed with `simlin_project_unref`
SimlinProject *simlin_project_open_systems(const uint8_t *data,
                                           uintptr_t len,
                                           SimlinError **out_error);

// Check if a project's model can be simulated
//
// Returns true if the model can be simulated (i.e., can be compiled to a VM
// without errors), false otherwise. This is a quick check for the UI to determine
// if the "Run Simulation" button should be enabled.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `model_name` may be null (defaults to "main") or must be a valid UTF-8 C string
bool simlin_project_is_simulatable(SimlinProject *project,
                                   const char *model_name,
                                   SimlinError **out_error);

// Get all errors in a project including static analysis and compilation errors
//
// Returns NULL if no errors exist in the project. This function collects all
// static errors (equation parsing, unit checking, etc.) and also attempts to
// compile the "main" model to find any compilation-time errors.
//
// The caller must free the returned error object using `simlin_error_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - The returned pointer must be freed with `simlin_error_free`
SimlinError *simlin_project_get_errors(SimlinProject *project, SimlinError **out_error);

// Opens a Vensim VDF (binary simulation data) file from a byte buffer.
//
// Auto-detects the container kind from the file magic: simulation-run files
// (`0x52`), sensitivity-run files (`0x53`), and dataset files (`0x41`) are
// all supported. On success returns a `SimlinResults` handle (release with
// `simlin_results_unref`); on failure returns NULL with an error stored in
// `out_error`.
//
// Malformed input reports an error rather than crashing: the engine's VDF
// readers are total on arbitrary bytes (pinned by the engine's
// truncation/corruption sweep test), and the `catch_unwind` here is
// defense-in-depth for unwind builds (release builds compile with
// panic=abort, where unwinding never starts).
//
// # Safety
// - `data` must point to `len` valid bytes (may be NULL only when `len` is 0)
SimlinResults *simlin_results_open_vdf(const uint8_t *data, uintptr_t len, SimlinError **out_error);

// Increments the reference count of a results handle
//
// # Safety
// - `results` must be a valid pointer to a SimlinResults
void simlin_results_ref(SimlinResults *results);

// Decrements the reference count and frees the results handle if it reaches zero
//
// # Safety
// - `results` must be a valid pointer to a SimlinResults
void simlin_results_unref(SimlinResults *results);

// Gets the number of time steps in the results
//
// # Safety
// - `results` must be a valid pointer to a SimlinResults
void simlin_results_get_stepcount(SimlinResults *results,
                                  uintptr_t *out_count,
                                  SimlinError **out_error);

// Gets the number of named series in the results (including `time`)
//
// # Safety
// - `results` must be a valid pointer to a SimlinResults
void simlin_results_get_var_count(SimlinResults *results,
                                  uintptr_t *out_count,
                                  SimlinError **out_error);

// Gets the (sorted) names of the series in the results.
//
// Call with `max == 0` to query the count without copying names.
//
// # Safety
// - `results` must be a valid pointer to a SimlinResults
// - `result` must be a valid pointer to an array of at least `max` char pointers
// - The returned strings are owned by the caller and must be freed with simlin_free_string
void simlin_results_get_var_names(SimlinResults *results,
                                  char **result,
                                  uintptr_t max,
                                  uintptr_t *out_written,
                                  SimlinError **out_error);

// Gets the time series for a named variable in the results
//
// # Safety
// - `results` must be a valid pointer to a SimlinResults
// - `name` must be a valid C string
// - `results_ptr` must point to allocated memory of at least `len` doubles
void simlin_results_get_series(SimlinResults *results,
                               const char *name,
                               double *results_ptr,
                               uintptr_t len,
                               uintptr_t *out_written,
                               SimlinError **out_error);

// Serialize a project to binary protobuf format
//
// Serializes the project's datamodel to Simlin's native protobuf format.
// This is the recommended format for saving and restoring projects, as it
// preserves all project data with perfect fidelity. The serialized bytes
// can be loaded later with `simlin_project_open_protobuf`.
//
// Caller must free output with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `out_buffer` and `out_len` must be valid pointers
// - `out_error` may be null
void simlin_project_serialize_protobuf(SimlinProject *project,
                                       uint8_t **out_buffer,
                                       uintptr_t *out_len,
                                       SimlinError **out_error);

// Serializes a project to JSON format.
//
// # Safety
// - `project` must point to a valid `SimlinProject`.
// - `out_buffer` and `out_len` must be valid pointers where the serialized
//   bytes and length will be written.
// - `out_error` must be a valid pointer for receiving error details and may
//   be set to null on success.
//
// # Thread Safety
// - This function is thread-safe for concurrent calls with the same `project` pointer.
// - The project's datamodel is held in a `Mutex`, so concurrent readers serialize on it.
// - Multiple threads may safely access the same project concurrently.
// - Different projects may also be serialized concurrently from different threads safely.
//
// # Ownership
// - Serialization creates a deep copy of the project datamodel via `clone()`.
// - The original `project` remains fully usable after serialization.
// - The returned buffer is exclusively owned by the caller and MUST be freed with `simlin_free`.
// - The caller is responsible for freeing the buffer even if subsequent operations fail.
//
// # Buffer Lifetime
// - The serialized JSON buffer remains valid until `simlin_free` is called on it.
// - Multiple serializations can be performed concurrently (separate buffers are independent).
// - It is safe to serialize the same project multiple times.
void simlin_project_serialize_json(SimlinProject *project,
                                   uint32_t format,
                                   bool include_stdlib,
                                   uint8_t **out_buffer,
                                   uintptr_t *out_len,
                                   SimlinError **out_error);

// Serialize a project to XMILE format
//
// Exports a project to XMILE format, the industry standard interchange format
// for system dynamics models. The output buffer contains the XML document as
// UTF-8 encoded bytes.
//
// Caller must free output with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `out_buffer` and `out_len` must be valid pointers
// - `out_error` may be null
void simlin_project_serialize_xmile(SimlinProject *project,
                                    uint8_t **out_buffer,
                                    uintptr_t *out_len,
                                    SimlinError **out_error);

// Serialize a project to Vensim MDL format
//
// Exports the project's single model (plus any macro-marked models, emitted
// as `:MACRO:` blocks) as Vensim MDL text, including the sketch section for
// a model that has a diagram view. The output buffer contains UTF-8 text.
//
// The MDL surface cannot represent every Simlin construct. The engine's
// lossiness contract (`simlin_formats::mdl::project_to_mdl_with_warnings`)
// splits the gap in two, and this function surfaces both halves separately:
//
// - **Hard errors** (a project with more than one ordinary model, an
//   ordinary module instance, an unreconstructable macro cluster) fail the
//   export: `out_error` is set and no buffer is produced.
// - **Lossiness warnings** (a dropped non-negative flag, a discrete or
//   extrapolating lookup emitted in the closest representable form, a
//   truncated group name, ...) do NOT fail the export. The text is still
//   written, and each warning is reported as a `Warning`-severity detail on
//   `out_collected_errors` (an aggregate `SimlinError`, freed with
//   `simlin_error_free`; NULL when there were no warnings). Pass NULL for
//   `out_collected_errors` to discard the warnings. This mirrors how
//   `simlin_project_apply_patch` separates a rejection (`out_error`) from
//   the diagnostics it collected along the way (`out_collected_errors`).
//
// Caller must free the output buffer with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `out_buffer` and `out_len` must be valid pointers
// - `out_collected_errors` may be null
// - `out_error` may be null
void simlin_project_serialize_mdl(SimlinProject *project,
                                  uint8_t **out_buffer,
                                  uintptr_t *out_len,
                                  SimlinError **out_collected_errors,
                                  SimlinError **out_error);

// Check whether saving a project in a format keeps what its model means
//
// Saves the project in `format` (a `SimlinSaveFormat`), reads the save back
// as a host would open it, and compares the model the save holds with the
// project's two ways (see `simlin_save_check`):
//
// - its definition: the simulation specs, each dimension's elements, parent
//   and mappings, and each variable's kind, dimensions, elements, equations
//   (in their canonical form), `:EXCEPT:` default, initial values, graphical
//   functions, flows and the markings that change a simulation, whether or
//   not the project simulates;
// - when the project simulates, every variable's series, value for value.
//
// When the check cannot be sure a save keeps the meaning, it reports a
// change. Units, documentation and views are not meaning, and the check
// says nothing of them.
//
// Each change is a wire-`Generic` detail on the aggregate `SimlinError`
// stored in `out_changes`: kind `Variable` with `variable_name` set when one
// variable is at fault, else kind `Model`, with `model_name` set when the
// change is in one model. `message` is `"<format> save: <reason>"` and
// `details` the bare reason, such as `'demands1' is defined over dim2, not
// dim`. The aggregate's own message counts them: `Saving as Vensim MDL
// changes what this model means in 3 ways`.
//
// The verdict is `out_changes` itself: NULL when the save keeps the model's
// meaning, and otherwise the save must not be made in place. A detail's
// severity only grades its change: `Error` when the save's results differ
// from the project's, `Warning` when only its definition does (an equation
// the run never reaches, an `:EXCEPT:` default that fills no element). A
// non-negative marking a stock or flow loses or gains is an `Error` (an
// auxiliary's means nothing to the engine and is not compared): the engine
// does not enforce the marking, so no run of it shows whether the marking
// binds, and a simulator that enforces it computes other results wherever
// it does. When neither the project nor its save simulates, every detail is
// a `Warning`, since there are no results to compare.
//
// `data_dir` is the directory the project's external data files are found
// in, as `simlin_project_open_vensim_with_data` takes it, so an MDL save's
// data references resolve as the project's did. Pass NULL for a project
// opened without one. As there, it is read only when the `file_io` feature
// is enabled.
//
// Fails, with `out_error` set and `out_changes` NULL, when `format` is not a
// `SimlinSaveFormat` or cannot hold the project at all (MDL holds one model),
// as the serialize functions fail.
//
// The check saves, reads and simulates the project and its save, so it
// takes as long as those do: a host runs it off its main thread. It holds
// the project's lock only to share its datamodel.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `data_dir` may be null; when non-null it must point to `data_dir_len`
//   bytes of valid UTF-8 naming a directory
// - `out_changes` must be a valid pointer
// - `out_error` may be null
void simlin_project_check_save(SimlinProject *project,
                               uint32_t format,
                               const uint8_t *data_dir,
                               uintptr_t data_dir_len,
                               SimlinError **out_changes,
                               SimlinError **out_error);

// Serialize a project to systems format
//
// Exports a project to the systems format (`.txt` line-oriented notation).
// The output buffer contains the text as UTF-8 encoded bytes.
//
// Caller must free output with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `out_buffer` and `out_len` must be valid pointers
// - `out_error` may be null
void simlin_project_serialize_systems(SimlinProject *project,
                                      uint8_t **out_buffer,
                                      uintptr_t *out_len,
                                      SimlinError **out_error);

// Render a project model's diagram as SVG
//
// Renders the stock-and-flow diagram for the named model to a standalone
// SVG document (UTF-8 encoded). The output includes embedded CSS styles
// and is suitable for display or export.
//
// A model without a stock-and-flow view (e.g. one built programmatically
// through the patch API) is rendered with an automatically generated
// layout; the generated view is transient and not persisted.
//
// Caller must free output with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `model_name` must be a valid null-terminated UTF-8 string
// - `out_buffer` and `out_len` must be valid pointers
// - `out_error` may be null
void simlin_project_render_svg(SimlinProject *project,
                               const char *model_name,
                               uint8_t **out_buffer,
                               uintptr_t *out_len,
                               SimlinError **out_error);

// Render a project model's diagram as a scene display list
//
// Returns the stock-and-flow diagram for the named model as a
// resolution-independent display list, UTF-8 JSON: each drawn element's
// shapes (rectangles, circles, and paths of move, line, cubic and close
// commands), label lines and sparkline slot, in draw order, with every SVG
// arc converted to cubics and every SVG transform applied. The geometry is
// the geometry `simlin_project_render_svg` draws; `docs/design/diagram-scene.md`
// is the format's contract.
//
// A model without a stock-and-flow view (e.g. one built programmatically
// through the patch API) is rendered with an automatically generated
// layout; the generated view is transient and not persisted.
//
// Caller must free output with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `model_name` must be a valid null-terminated UTF-8 string
// - `out_buffer` and `out_len` must be valid pointers
// - `out_error` may be null
void simlin_project_render_scene(SimlinProject *project,
                                 const char *model_name,
                                 uint8_t **out_buffer,
                                 uintptr_t *out_len,
                                 SimlinError **out_error);

// Render a project model's diagram as a PNG image
//
// Renders the stock-and-flow diagram for the named model to a PNG image.
// The SVG is generated internally and then rasterized with the Roboto Light
// font embedded in the binary. Pass `width = 0` and `height = 0` to use
// the SVG's intrinsic dimensions. When only one dimension is non-zero the
// other is derived from the aspect ratio. When both are non-zero, `width`
// takes precedence and `height` is derived from the aspect ratio.
//
// A model without a stock-and-flow view (e.g. one built programmatically
// through the patch API) is rendered with an automatically generated
// layout; the generated view is transient and not persisted.
//
// Only available with the `png_render` feature (on by default; the browser
// wasm artifact is built without it to keep the resvg/text-shaping stack
// out of the bundle browsers download).
//
// Caller must free output with `simlin_free`.
//
// # Safety
// - `project` must be a valid pointer to a SimlinProject
// - `model_name` must be a valid null-terminated UTF-8 string
// - `out_buffer` and `out_len` must be valid pointers
// - `out_error` may be null
void simlin_project_render_png(SimlinProject *project,
                               const char *model_name,
                               uint32_t width,
                               uint32_t height,
                               uint8_t **out_buffer,
                               uintptr_t *out_len,
                               SimlinError **out_error);

// Creates a new simulation context
//
// The loops of any simulation can be asked for once it has run, and one that
// nobody asks for its loops pays nothing for them. All that `enable_ltm` does is
// to have `simlin_project_get_errors` say so where a model's loops have no scores
// (a `ConveyorLtmDegraded` or `QueueLtmDegraded` warning that names the stock).
//
// A model that does not compile still gets a simulation: the failure is
// kept and reported by the first call that runs it (`simlin_sim_run_to`,
// `simlin_sim_run_to_end`), so `simlin_project_get_errors`, not a NULL
// here, is how a host learns before running that a model cannot run.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
SimlinSim *simlin_sim_new(SimlinModel *model, bool enable_ltm, SimlinError **out_error);

// Increments the reference count of a simulation
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_ref(SimlinSim *sim);

// Decrements the reference count and frees the simulation if it reaches zero
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_unref(SimlinSim *sim);

// Runs the simulation to a specified time
//
// Every step at or before `time` is evaluated, and the simulation rests at
// the next step, not yet evaluated, which is what `simlin_sim_get_value`
// then reads; after the final step that is one step past the stop time, and
// a further call takes no step.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_run_to(SimlinSim *sim, double time, SimlinError **out_error);

// Runs the simulation to completion
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_run_to_end(SimlinSim *sim, SimlinError **out_error);

// Gets the number of time steps in the results, or of a run that is not at its end
// that it has saved so far. It is an error to ask before it has run at all.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_get_stepcount(SimlinSim *sim, uintptr_t *out_count, SimlinError **out_error);

// Resets the simulation to its initial state
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_reset(SimlinSim *sim, SimlinError **out_error);

// Runs just the initial-value evaluation phase of the simulation.
//
// After calling this, `simlin_sim_get_value` can read the t=0 values.
// Calling this multiple times is safe (it is idempotent).
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_run_initials(SimlinSim *sim, SimlinError **out_error);

// Gets a single value from the simulation
//
// After `simlin_sim_run_to`, the value in the state the simulation rests in:
// the next step, not yet evaluated (its stocks integrated, its flows and
// auxiliaries computed from them); after the final step, one step past the
// stop time. After `simlin_sim_run_to_end`, the last saved row.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - `name` must be a valid C string
// - `result` must be a valid pointer to a double
void simlin_sim_get_value(SimlinSim *sim,
                          const char *name,
                          double *out_value,
                          SimlinError **out_error);

// Sets a persistent value for a simple constant variable by name.
//
// The value persists across `simlin_sim_reset`. Call `simlin_sim_clear_values`
// to remove all overrides and restore compiled defaults.
//
// Can be called after `simlin_sim_run_to_end` too: the value is kept, and set
// in the run that a reset makes.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - `name` must be a valid C string
void simlin_sim_set_value(SimlinSim *sim, const char *name, double val, SimlinError **out_error);

// Clears all constant value overrides, restoring original compiled values.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_clear_values(SimlinSim *sim, SimlinError **out_error);

// Sets the value for a simple-constant variable at the last saved timestep
// by data-buffer offset.
//
// This edits the LAST ROW of the saved results table in place -- it is only
// usable after `simlin_sim_run_to_end` has produced results, and it does NOT
// stage an override for the next `simlin_sim_reset` (use
// `simlin_sim_set_value` for the persistent-override contract).
//
// The offset is validated the same way `simlin_sim_set_value` validates a
// name: only a number written in the model is writable; any computed
// variable's offset rejects with `BadOverride` so saved simulation output
// cannot be silently rewritten.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_set_value_by_offset(SimlinSim *sim,
                                    uintptr_t offset,
                                    double val,
                                    SimlinError **out_error);

// Gets the column offset for a variable by name
//
// Returns the column offset for a variable name at the current context, or -1 if not found.
// This canonicalizes the name and resolves in the run if present, otherwise in results.
// Intended for debugging/tests to verify name->offset resolution.
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - `name` must be a valid C string
void simlin_sim_get_offset(SimlinSim *sim,
                           const char *name,
                           uintptr_t *out_offset,
                           SimlinError **out_error);

// Gets the number of simulation-level variable names (flattened offsets).
//
// Available immediately after `simlin_sim_new` (no simulation run needed).
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
void simlin_sim_get_var_count(SimlinSim *sim, uintptr_t *out_count, SimlinError **out_error);

// Gets the simulation-level variable names (flattened offsets).
//
// Available immediately after `simlin_sim_new` (no simulation run needed).
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - `result` must be a valid pointer to an array of at least `max` char pointers
// - The returned strings are owned by the caller and must be freed with simlin_free_string
void simlin_sim_get_var_names(SimlinSim *sim,
                              char **result,
                              uintptr_t max,
                              uintptr_t *out_written,
                              SimlinError **out_error);

// Gets a time series for a variable
//
// # Safety
// - `sim` must be a valid pointer to a SimlinSim
// - `name` must be a valid C string
// - `results_ptr` must point to allocated memory of at least `len` doubles
void simlin_sim_get_series(SimlinSim *sim,
                           const char *name,
                           double *results_ptr,
                           uintptr_t len,
                           uintptr_t *out_written,
                           SimlinError **out_error);

// Write the tool catalog -- every tool's name, description, effect, and the
// JSON Schema of its input and of its output -- as UTF-8 JSON to a buffer the
// caller frees with `simlin_free`: `{"tools": [{"name", "description",
// "effect", "inputSchema", "outputSchema"}, ...]}`.
//
// # Safety
// - `out_buf` and `out_len` must be valid pointers
void simlin_tools_describe(uint8_t **out_buf, uintptr_t *out_len, SimlinError **out_error);

// Make a tool session over `model`, which it keeps alive until the session's
// last reference is dropped with `simlin_tool_session_unref`.
//
// # Safety
// - `model` must be a valid pointer to a SimlinModel
SimlinToolSession *simlin_tool_session_new(SimlinModel *model, SimlinError **out_error);

// Increment a tool session's reference count.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession, or NULL
void simlin_tool_session_ref(SimlinToolSession *session);

// Decrement a tool session's reference count, releasing it (and its reference
// to its model) at zero.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession, or NULL
void simlin_tool_session_unref(SimlinToolSession *session);

// Answer a call of the tool named `name` with `input` (`input_len` bytes of
// UTF-8 JSON; empty means `{}`), writing the output JSON to a buffer the
// caller frees with `simlin_free` and whether it is a refusal to
// `out_is_error`. A refusal names the rule the call broke and the repair,
// for the agent to read: a host hands it back as the tool's result, never as
// an exception that ends the agent's turn.
//
// One entry point, two lock footprints, chosen by the tool's effect
// (`simlin_tools::ToolName::effect`) before any lock is taken.
//
// A tool that reads answers the project as it is when the call starts, at
// that revision. It holds the session for the call, and the project's
// datamodel only while it takes the contents it answers from (shared, not
// copied) and their revision, so what a person does with the project meanwhile
// -- an edit, a run, a look at its loops -- waits for no call.
//
// Only a call on the same session does. When that is an edit, the call stops
// for it between units of its work (a slice of a simulation, some milliseconds
// of a search for loops) and answers a refusal with `"interrupted": true` that
// kept nothing. A host that retries by itself does so once the edit is made, and
// never in a loop against a session that stays busy.
//
// A tool that edits (`edit_model`) is a writer, as
// `simlin_project_apply_patch` is: it holds the session and the datamodel for
// the whole call, so nothing lands between its gate and its edit, and when the
// gate passes it makes the edit before it returns
// (`simlin_tools::ToolOutput::edited`), the contents replaced by the edited
// project, which advances the revision. An edit its gate refuses is a refusal,
// with `out_is_error` set; it and an edit that changes nothing leave the
// project and its revision as they were. It stops for no other work.
//
// A call its host cancels (`simlin_tool_session_cancel`) stops at its
// checkpoints and answers a refusal with `"cancelled": true`, which no host
// retries.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession
// - `name` must be a valid C string
// - `input` must point to `input_len` bytes, or be NULL when it is zero
// - `out_buf`, `out_len` and `out_is_error` must be valid pointers
void simlin_tool_session_call(SimlinToolSession *session,
                              const char *name,
                              const uint8_t *input,
                              uintptr_t input_len,
                              uint8_t **out_buf,
                              uintptr_t *out_len,
                              bool *out_is_error,
                              SimlinError **out_error);

// Cancel the session's tool calls under way -- the one answering and any
// waiting for the session -- as a host does when what they were for is gone,
// such as the window whose analysis a call runs: each stops at its next
// checkpoint, between units of its work, or, still waiting for the session,
// as it gets it, and answers a refusal
// with `"cancelled": true` that kept nothing, which a host does not retry. A
// call made after this returns runs as usual. It returns at once, without
// waiting for the calls to stop, and takes no lock, so any thread may make
// it, one inside a call included. It cancels only `simlin_tool_session_call`,
// a call of a tool that edits included, which is cancelled before its edit
// is made or not at all: a host's own reads of the session's runs go on. A
// NULL `session` is a no-op.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession, or NULL
void simlin_tool_session_cancel(SimlinToolSession *session);

// Forget the session's run named `name` -- its series and its plan -- as a
// host does when the person discards it: no tool reads it again, the listing
// leaves it out, and a run made from it keeps what it changed. Whether the
// session had it goes to `out_forgotten`, which may be NULL; a run it never
// had is no error. `"current"`, the model as it is, is refused with
// `Generic`. Locks the session only.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession
// - `name` must be a valid C string
// - `out_forgotten` must be a valid pointer or NULL
void simlin_tool_session_forget_run(SimlinToolSession *session,
                                    const char *name,
                                    bool *out_forgotten,
                                    SimlinError **out_error);

// Write what changed in the session's model since the session's last
// `read_model` -- variables added, removed and changed (with which fields),
// and whether the sim specs changed -- as UTF-8 JSON to a buffer the caller
// frees with `simlin_free`, or `null` before the first read and when nothing
// did. A view edit changes nothing an agent read, so it is no change here,
// and what the session's own edits left is the agent's work, not news to it.
// What a host tells an agent about the person's work before its next turn.
// A project that no longer has the session's model fails with
// `DoesNotExist`, as the session's tool calls refuse it.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession
// - `out_buf` and `out_len` must be valid pointers
void simlin_tool_session_get_changes(SimlinToolSession *session,
                                     uint8_t **out_buf,
                                     uintptr_t *out_len,
                                     SimlinError **out_error);

// The results of the session's run named `name` -- `"current"` for the model
// as it is at the project's current revision, or a run an experiment made --
// as a standalone results handle the caller releases with
// `simlin_results_unref`: every saved series, for a host to chart, where the
// tools answer an agent with summaries. The revision the run was made at goes
// to `out_revision`, and whether the model has changed since (its diagrams
// aside) to `out_stale`; either may be NULL. NULL with `DoesNotExist` when
// the session has no such run, and with the reason when the model does not
// simulate. A read that must simulate stops, as a tool call does, for an edit
// that waits for the session, and keeps nothing: NULL with `Interrupted`, for a
// host that reads it again once the edit is made.
// The handle holds a copy of the run's series.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession
// - `name` must be a valid C string
// - `out_revision` and `out_stale` must be valid pointers or NULL
SimlinResults *simlin_tool_session_get_run(SimlinToolSession *session,
                                           const char *name,
                                           uint64_t *out_revision,
                                           bool *out_stale,
                                           SimlinError **out_error);

// Write the session's named runs, oldest first, as UTF-8 JSON to a buffer the
// caller frees with `simlin_free`: `[{"name", "revision", "stale", "gone",
// "from", "changes", "specs"}]`, where `stale` says the model has changed
// since the run (its diagrams aside), `gone` that a stale run's series are
// no longer kept, `from` names the run it started from, and `changes` and
// `specs` are everything it changed from the model, exactly as it ran: each
// `{"variable", "value" | "elements" | "equation", "tableDropped"?,
// "fromTime"?}`, and the specs it set (`start`, `stop`, `dt`, `method`).
// The run `"current"`, the model as it is, is always there and is not
// listed. What a host's run list, chart picker and "run again" read. Locks
// the session and, to take the contents, the datamodel.
//
// # Safety
// - `session` must be a valid pointer to a SimlinToolSession
// - `out_buf` and `out_len` must be valid pointers
void simlin_tool_session_list_runs(SimlinToolSession *session,
                                   uint8_t **out_buf,
                                   uintptr_t *out_len,
                                   SimlinError **out_error);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* SIMLIN_ENGINE2_H */
