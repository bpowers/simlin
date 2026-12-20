const eslint = require('@eslint/js');
const tseslint = require('@typescript-eslint/eslint-plugin');
const tsParser = require('@typescript-eslint/parser');
const reactPlugin = require('eslint-plugin-react');
const prettierConfig = require('eslint-config-prettier');

const baseConfig = {
  files: ['**/*.ts', '**/*.tsx'],
  languageOptions: {
    parser: tsParser,
    parserOptions: {
      ecmaVersion: 2020,
      sourceType: 'module',
    },
    globals: {
      console: 'readonly',
      process: 'readonly',
      Buffer: 'readonly',
      __dirname: 'readonly',
      __filename: 'readonly',
      exports: 'writable',
      module: 'writable',
      require: 'readonly',
      global: 'readonly',
      URL: 'readonly',
      // Browser globals
      window: 'readonly',
      document: 'readonly',
      navigator: 'readonly',
      Image: 'readonly',
      fetch: 'readonly',
      setTimeout: 'readonly',
      clearTimeout: 'readonly',
      setImmediate: 'readonly',
      queueMicrotask: 'readonly',
      requestAnimationFrame: 'readonly',
      JSX: 'readonly',
      customElements: 'readonly',
    },
  },
  plugins: {
    '@typescript-eslint': tseslint,
  },
  rules: {
    ...eslint.configs.recommended.rules,
    ...tseslint.configs.recommended.rules,
    '@typescript-eslint/explicit-function-return-type': 'off',
    '@typescript-eslint/no-empty-function': 'off',
    '@typescript-eslint/no-use-before-define': 'off',
    '@typescript-eslint/no-explicit-any': 'error',
    '@typescript-eslint/restrict-template-expressions': 'off',
    '@typescript-eslint/no-unsafe-member-access': 'off',
    '@typescript-eslint/no-unused-vars': [
      'warn',
      {
        argsIgnorePattern: '^_',
      },
    ],
    '@typescript-eslint/no-empty-object-type': ['error', { allowObjectTypes: 'always', allowInterfaces: 'always' }],
    '@typescript-eslint/no-require-imports': 'off',
    'no-empty': ['error', { allowEmptyCatch: true }],
    'no-prototype-builtins': 'off',
    'react/no-unescaped-entities': 'off',
    'no-case-declarations': 'off',
    'no-constant-binary-expression': 'off',
    'valid-typeof': 'off',
    'no-useless-escape': 'off',
    // Disable rules that conflict with prettier
    ...prettierConfig.rules,
  },
};

const reactConfig = {
  files: ['**/*.tsx'],
  plugins: {
    react: reactPlugin,
  },
  rules: {
    ...reactPlugin.configs.recommended.rules,
    'react/no-unescaped-entities': 'off',
  },
  settings: {
    react: {
      // eslint-plugin-react 7.37.5, its newest, says that it knows eslint up to
      // 9. The rules we use do the same on 10 if it need not look for the version
      // of React, for which it calls what eslint 10 no longer has. When it names
      // 10 itself, this can be 'detect', and the exception for it in the root
      // package.json (`pnpm.peerDependencyRules`) can go:
      // https://github.com/jsx-eslint/eslint-plugin-react/issues/3977
      version: '19.3',
    },
  },
};

// Test files used to need a block declaring `describe`/`it`/`expect`/`jest` as
// ambient globals. Rstest keeps test globals off, so every helper arrives as an
// ordinary import and no test-runner entry belongs here.

const createConfig = (options = {}) => {
  const configs = [];

  // Add ignore patterns first if provided
  if (options.ignorePatterns) {
    options.ignorePatterns.push('eslint.*.js');
    configs.push({
      ignores: options.ignorePatterns,
    });
  }

  configs.push(baseConfig);

  if (options.react) {
    configs.push(reactConfig);
  }

  if (options.project) {
    baseConfig.languageOptions.parserOptions.project = options.project;
  }

  return configs;
};

module.exports = { createConfig };
