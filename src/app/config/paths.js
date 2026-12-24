'use strict';

const path = require('path');
const fs = require('fs');

// Make sure any symlinks in the project folder are resolved:
const appDirectory = fs.realpathSync(process.cwd());
const resolveApp = relativePath => path.resolve(appDirectory, relativePath);

module.exports = {
  appPath: resolveApp('.'),
  appBuild: resolveApp('build'),
  componentBuild: resolveApp('build-component'),
  appHtml: resolveApp('public/index.html'),
  appIndexJs: resolveApp('index.tsx'),
  componentIndexJs: resolveApp('index-component.tsx'),
};
