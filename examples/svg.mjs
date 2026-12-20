// Writes a model's diagram as SVG.   node svg.mjs MODEL_FILE > diagram.svg

import { readFileSync } from 'fs';

import { Project } from '../src/engine/lib/index.js';

const [file] = process.argv.slice(2);
const contents = readFileSync(file);
const project = file.endsWith('.mdl') ? await Project.openVensim(contents) : await Project.open(contents);
process.stdout.write(await project.renderSvgString('main'));
await project.dispose();
