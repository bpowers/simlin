const { createConfig } = require('../../eslint.config.shared');

module.exports = createConfig({
  react: true,
  project: ['./tsconfig.browser.json', './tsconfig.tests.json'],
  ignorePatterns: [
    'build/',
    'build-component/',
    'scripts/',
    'config/',
  ],
});