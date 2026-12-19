const svelte = require('eslint-plugin-svelte');
const ts = require('typescript-eslint');
module.exports = [
  ...ts.configs.recommended,
  ...svelte.configs['flat/recommended'],
  {
    files: ['ui/src/**/*.svelte'],
    languageOptions: { parserOptions: { parser: ts.parser, extraFileExtensions: ['.svelte'] } },
    rules: { 'svelte/no-at-html-tags': 'error' }
  }
];
