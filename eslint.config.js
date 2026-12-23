const { createConfig } = require('./eslint.config.shared');

module.exports = createConfig({
  react: true,
  ignorePatterns: [
    'node_modules/',
    'build/',
    'dist/',
    'lib/',
    'lib.browser/',
    'lib.module/',
    // Rust target directories
    'target/',
    // Generated files
    '*.pb.js',
    '*.pb.ts',
    '*.pb.d.ts',
    // Build outputs
    'public/',
    'website/build/',
    'src/app/build/',
    'src/app/build-component/',
  ],
});