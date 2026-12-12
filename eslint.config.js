const svelte = require('eslint-plugin-svelte');
module.exports = [
  ...svelte.configs['flat/recommended'],
  { files: ['ui/src/**/*.svelte'], rules: { 'svelte/no-at-html-tags': 'error' } }
];
