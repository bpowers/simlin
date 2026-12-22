"""Tests for _ffi_build: the header-to-cdef transformation, and when the build
needs the static library."""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

import simlin
from simlin._ffi_build import _header_to_cdef

PROJECT = Path(__file__).resolve().parent.parent

SAMPLE_HEADER = """\
#ifndef SIMLIN_ENGINE2_H
#define SIMLIN_ENGINE2_H

#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>

#define SIMLIN_VARTYPE_STOCK (1 << 0)

typedef enum {
  SIMLIN_ERROR_CODE_NO_ERROR = 0,
  SIMLIN_ERROR_CODE_GENERIC = 32,
} SimlinErrorCode;

typedef struct {
  uint8_t _private[0];
} SimlinProject;

typedef struct {
  char *from;
  char *to;
} SimlinLink;

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

void simlin_project_ref(SimlinProject *project);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* SIMLIN_ENGINE2_H */
"""


class TestHeaderToCdef:
    """Verify _header_to_cdef strips preprocessor and rewrites structs."""

    def test_strips_include_guard(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "#ifndef" not in cdef
        assert "SIMLIN_ENGINE2_H" not in cdef

    def test_strips_includes(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "#include" not in cdef

    def test_converts_defines_to_placeholder(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "#define SIMLIN_VARTYPE_STOCK ..." in cdef
        assert "(1 << 0)" not in cdef

    def test_converts_opaque_structs(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "typedef struct SimlinProject SimlinProject;" in cdef
        assert "_private" not in cdef

    def test_preserves_real_structs(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "char *from;" in cdef
        assert "SimlinLink" in cdef

    def test_strips_extern_c(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert 'extern "C"' not in cdef
        assert "__cplusplus" not in cdef

    def test_preserves_function_declarations(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "void simlin_project_ref(SimlinProject *project);" in cdef

    def test_preserves_enums(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "SIMLIN_ERROR_CODE_NO_ERROR = 0" in cdef
        assert "SIMLIN_ERROR_CODE_GENERIC = 32" in cdef

    def test_adds_uintptr_typedef(self) -> None:
        cdef = _header_to_cdef(SAMPLE_HEADER)
        assert "typedef size_t uintptr_t;" in cdef

    def test_real_header_parses(self) -> None:
        """The actual simlin.h should transform without error."""
        if env_root := os.environ.get("SIMLIN_REPO_ROOT"):
            header_path = Path(env_root) / "src" / "libsimlin" / "simlin.h"
        else:
            header_path = Path(__file__).resolve().parents[2] / "libsimlin" / "simlin.h"
        if not header_path.exists():
            pytest.skip(f"simlin.h not found at {header_path}")
        header_text = header_path.read_text()
        cdef = _header_to_cdef(header_text)
        assert "simlin_project_open_xmile" in cdef
        assert "simlin_sim_run_to_end" in cdef


class TestWithoutTheStaticLibrary:
    """What can be done in a checkout whose libsimlin.a is not built. Pinned to a
    path that is not there, as SIMLIN_STATIC_LIB, so the one this checkout has
    does not stand in for it."""

    @pytest.fixture
    def library(self, tmp_path: Path) -> Path:
        # An installed wheel is tested without the checkout's build environment.
        if Path(simlin.__file__).resolve().parent != PROJECT / "simlin":
            pytest.skip("setup.py is loadable only from a source checkout")
        return tmp_path / "libsimlin.a"

    def run(self, library: Path, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, *args],
            cwd=PROJECT,
            env={**os.environ, "SIMLIN_STATIC_LIB": str(library)},
            capture_output=True,
            text=True,
        )

    def test_the_metadata_can_be_read(self, library: Path, tmp_path: Path) -> None:
        """The calls `uv lock` makes. GitHub's security updates of uv.lock run it
        on a machine without Rust."""
        script = (
            "import sys; from setuptools import build_meta as b; "
            "out = sys.argv[1]; "  # the hooks put their own arguments in its place
            "b.get_requires_for_build_editable(); "
            "b.prepare_metadata_for_build_editable(out)"
        )
        result = self.run(library, "-c", script, str(tmp_path))
        assert result.returncode == 0, result.stderr
        (metadata,) = tmp_path.glob("*.dist-info/METADATA")
        assert "Requires-Dist: pandas" in metadata.read_text()

    def test_building_the_extension_says_what_is_missing(
        self, library: Path, tmp_path: Path
    ) -> None:
        build = ["build_ext", "--build-lib", str(tmp_path), "--build-temp", str(tmp_path)]
        result = self.run(library, "setup.py", *build)
        assert result.returncode != 0
        assert f"{library} does not exist" in result.stderr
        assert "cargo build --release" in result.stderr
