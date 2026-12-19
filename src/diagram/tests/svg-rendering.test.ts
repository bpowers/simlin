// Copyright 2026 The Simlin Authors. All rights reserved.
// Use of this source code is governed by the Apache License,
// Version 2.0, that can be found in the LICENSE file.

import { describe, it, expect, beforeAll } from '@rstest/core';

import * as fs from 'fs';
import * as path from 'path';

import { init, reset } from '@simlin/engine/internal/wasm';
import { simlin_project_open_xmile, simlin_project_render_svg } from '../../engine/src/internal/import-export';
import { simlin_project_serialize_json, simlin_project_unref } from '../../engine/src/internal/project';
import { SimlinJsonFormat } from '../../engine/src/internal/types';
import { Project, projectFromJson } from '@simlin/core/datamodel';
import { AuxRadius } from '../drawing/default';
import { renderSvgToString } from '../render-common';

function loadXmile(relativePath: string): Uint8Array {
  const fullPath = path.join(__dirname, '..', '..', '..', relativePath);
  if (!fs.existsSync(fullPath)) {
    throw new Error(`Required test model not found: ${fullPath}`);
  }
  return fs.readFileSync(fullPath);
}

describe('SVG rendering cross-language comparison', () => {
  beforeAll(async () => {
    const wasmPath = path.join(__dirname, '..', '..', 'engine', 'core', 'libsimlin.wasm');
    if (!fs.existsSync(wasmPath)) {
      throw new Error(`WASM module not found at ${wasmPath}. Run build.sh first.`);
    }
    const wasmBuffer = fs.readFileSync(wasmPath);
    reset();
    await init(wasmBuffer);
  });

  const testModels = [
    'test/test-models/samples/teacup/teacup_w_diagram.xmile',
    'test/test-models/samples/SIR/SIR.xmile',
    'test/alias1/alias1.stmx',
    'test/test-models/samples/bpowers-hares_and_lynxes_modules/model.stmx',
    'test/arrays1/arrays.stmx',
  ];

  function expectIdenticalSvg(xmileData: Uint8Array): string {
    // Rust rendering via WASM
    const projectPtr = simlin_project_open_xmile(xmileData);

    let rustSvg: string;
    try {
      const svgBytes = simlin_project_render_svg(projectPtr, 'main');
      rustSvg = new TextDecoder().decode(svgBytes);
    } finally {
      simlin_project_unref(projectPtr);
    }

    // TypeScript rendering via React
    const projectPtr2 = simlin_project_open_xmile(xmileData);
    let tsSvg: string;
    try {
      const jsonBytes = simlin_project_serialize_json(projectPtr2, SimlinJsonFormat.Native);
      const jsonStr = new TextDecoder().decode(jsonBytes);
      const jsonProject = JSON.parse(jsonStr);
      const tsProject = projectFromJson(jsonProject);
      const [svg] = renderSvgToString(tsProject, 'main');
      tsSvg = svg;
    } finally {
      simlin_project_unref(projectPtr2);
    }

    expect(rustSvg).toBe(tsSvg);
    return rustSvg;
  }

  for (const modelFile of testModels) {
    it(`produces identical SVG for ${path.basename(modelFile)}`, () => {
      expectIdenticalSvg(loadXmile(modelFile));
    });
  }

  // The parity rows above cannot catch a bound both renderers leave out, so
  // the viewBox is checked against the alias itself. alias1's alias sits above
  // and left of every other node, which is where a viewBox bounded without
  // aliases cuts it off.
  it('holds an alias inside the static SVG viewBox', () => {
    const projectPtr = simlin_project_open_xmile(loadXmile('test/alias1/alias1.stmx'));
    let tsProject: Project;
    try {
      const jsonBytes = simlin_project_serialize_json(projectPtr, SimlinJsonFormat.Native);
      tsProject = projectFromJson(JSON.parse(new TextDecoder().decode(jsonBytes)));
    } finally {
      simlin_project_unref(projectPtr);
    }

    const alias = tsProject.models.get('main')?.views[0]?.elements.find((element) => element.type === 'alias');
    const [svg] = renderSvgToString(tsProject, 'main');
    const viewBox = /viewBox="([^"]*)"/.exec(svg);
    if (alias === undefined || viewBox === null) {
      throw new Error('alias1 must hold an alias and render a viewBox');
    }

    const [left, top, width, height] = viewBox[1].split(' ').map(Number);
    expect(left).toBeLessThanOrEqual(alias.x - AuxRadius);
    expect(top).toBeLessThanOrEqual(alias.y - AuxRadius);
    expect(left + width).toBeGreaterThanOrEqual(alias.x + AuxRadius);
    expect(top + height).toBeGreaterThanOrEqual(alias.y + AuxRadius);
  });

  // A center side is stored as an absent labelSide in the native JSON (the
  // engine's serialization of Center), so this is also the absent-side case.
  // None of the corpus models above uses one.
  it('produces identical SVG for elements whose label side is center', () => {
    const xmile = `<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>center labels</name><vendor>simlin</vendor><product version="1.0">simlin</product></header>
  <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <model>
    <variables>
      <stock name="Level"><eqn>1</eqn></stock>
      <aux name="Constant Rate"><eqn>1</eqn></aux>
    </variables>
    <views>
      <view>
        <stock name="Level" x="200" y="100" label_side="center"/>
        <aux name="Constant Rate" x="100" y="200" label_side="center"/>
      </view>
    </views>
  </model>
</xmile>`;
    expectIdenticalSvg(new TextEncoder().encode(xmile));
  });

  // A name with a period is stored in quotes, which are not part of the label.
  it('produces identical SVG, without the quotes, for a quoted name', () => {
    const xmile = `<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>quotes</name><vendor>simlin</vendor><product version="1.0">simlin</product></header>
  <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <model>
    <variables>
      <stock name="&quot;Level 1.5&quot;"><eqn>1</eqn></stock>
      <aux name="&quot;Goal 1.5&quot;"><eqn>1</eqn></aux>
    </variables>
    <views>
      <view>
        <stock name="&quot;Level 1.5&quot;" x="200" y="100"/>
        <aux name="&quot;Goal 1.5&quot;" x="100" y="200"/>
        <alias uid="9" x="300" y="200"><of>&quot;Goal 1.5&quot;</of></alias>
      </view>
    </views>
  </model>
</xmile>`;
    const svg = expectIdenticalSvg(new TextEncoder().encode(xmile));
    expect(svg.match(/Goal 1\.5/g)).toHaveLength(2);
    expect(svg).toContain('Level 1.5');
    expect(svg).not.toContain('&quot;');
  });

  // The takeoffs whose arc no slope describes: exactly half a circle, whose
  // center is on neither side of the chord, and a horizontal takeoff, either
  // way around. Both renderers drew these the wrong way around together, so the
  // direction is checked against the takeoff itself.
  it('draws half circles and horizontal takeoffs along their takeoff', () => {
    const takeoffs = [90, -90, 0, 180, -180];
    const xmile = `<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>arcs</name><vendor>simlin</vendor><product version="1.0">simlin</product></header>
  <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <model>
    <variables>
      <aux name="a"><eqn>1</eqn></aux>
      <aux name="b"><eqn>a</eqn></aux>
      <aux name="c"><eqn>a</eqn></aux>
    </variables>
    <views>
      <view>
        <aux name="a" x="300" y="300"/>
        <aux name="b" x="200" y="300"/>
        <aux name="c" x="385" y="385"/>
        ${takeoffs
          .flatMap((angle) =>
            ['b', 'c'].map((to) => `<connector angle="${angle}"><from>a</from><to>${to}</to></connector>`),
          )
          .join('')}
      </view>
    </views>
  </model>
</xmile>`;
    expectIdenticalSvg(new TextEncoder().encode(xmile));
  });

  // The parity rows cannot catch a bound both renderers leave out, so the
  // viewBox is checked against the arc itself: half a circle over a 100-wide
  // chord, standing 50 above both of its ends.
  it('holds an arc inside the static SVG viewBox', () => {
    const xmile = `<?xml version="1.0" encoding="utf-8"?>
<xmile version="1.0" xmlns="http://docs.oasis-open.org/xmile/ns/XMILE/v1.0">
  <header><name>arc</name><vendor>simlin</vendor><product version="1.0">simlin</product></header>
  <sim_specs><start>0</start><stop>1</stop><dt>1</dt></sim_specs>
  <model>
    <variables>
      <aux name="a"><eqn>1</eqn></aux>
      <aux name="b"><eqn>a</eqn></aux>
    </variables>
    <views>
      <view>
        <aux name="a" x="200" y="300"/>
        <aux name="b" x="300" y="300"/>
        <connector angle="90"><from>a</from><to>b</to></connector>
      </view>
    </views>
  </model>
</xmile>`;
    const source = new TextEncoder().encode(xmile);
    expectIdenticalSvg(source);
    const projectPtr = simlin_project_open_xmile(source);
    let tsProject: Project;
    try {
      const jsonBytes = simlin_project_serialize_json(projectPtr, SimlinJsonFormat.Native);
      tsProject = projectFromJson(JSON.parse(new TextDecoder().decode(jsonBytes)));
    } finally {
      simlin_project_unref(projectPtr);
    }
    const [svg] = renderSvgToString(tsProject, 'main');
    const viewBox = /viewBox="([^"]*)"/.exec(svg);
    if (viewBox === null) {
      throw new Error('the diagram must render a viewBox');
    }
    const [, top] = viewBox[1].split(' ').map(Number);
    expect(top).toBe(240);
  });
});
