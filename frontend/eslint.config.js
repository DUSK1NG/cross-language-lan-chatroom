import js from '@eslint/js';
import globals from 'globals';
import reactHooks from 'eslint-plugin-react-hooks';
import tseslint from 'typescript-eslint';

// The frontend reaches Tauri, and through it the network, files and SQLite, only via these two files.
const BRIDGE_FILES = ['src/bridge/chatBridge.ts', 'src/app/runtimeBridge.ts'];
const USE_BRIDGE = 'Go through the bridge (src/bridge/chatBridge.ts or src/app/runtimeBridge.ts) instead.';

/** What a file may not import. The bridge files may also use the Tauri API, and components/ui may use Radix. */
function restrictedImports({ tauri = false, radix = false } = {}) {
  const patterns = [];
  if (!tauri) {
    patterns.push({
      group: ['@tauri-apps/**', '!@tauri-apps/plugin-http', '!@tauri-apps/plugin-sql', '!@tauri-apps/plugin-fs'],
      message: USE_BRIDGE
    });
  }
  patterns.push(
    { group: ['@tauri-apps/plugin-http', '@tauri-apps/plugin-sql', '@tauri-apps/plugin-fs',
      'node:*', 'net', 'tls', 'http', 'https', 'ws', 'better-sqlite3', 'sqlite3'],
      message: 'Sockets, files and databases belong to the Rust side; reach them through the bridge.' });
  if (!radix) patterns.push({ group: ['@radix-ui/*'], message: 'Use the base components in components/ui/*, or add one there.' });
  patterns.push(
    { group: ['react-icons', 'react-icons/*', '@heroicons/*', '@tabler/icons*', '@mui/icons-material', '@material-ui/icons*'],
      message: 'Icons come from lucide-react.' });
  return ['error', { patterns }];
}

export default tseslint.config(
  { ignores: ['dist', 'node_modules', '*.config.*'] },
  {
    files: ['src/**/*.{ts,tsx}'],
    extends: [js.configs.recommended, ...tseslint.configs.recommended],
    languageOptions: { ecmaVersion: 2022, globals: globals.browser },
    plugins: { 'react-hooks': reactHooks },
    rules: {
      'react-hooks/rules-of-hooks': 'error',
      'react-hooks/exhaustive-deps': 'warn',
      '@typescript-eslint/no-unused-vars': ['error', { argsIgnorePattern: '^_', varsIgnorePattern: '^_' }],
      // Design tokens are the only colour source: no hex or rgb literals in components.
      'no-restricted-syntax': ['error',
        { selector: "Literal[value=/#[0-9a-fA-F]{3,8}\\b/]", message: 'Use a design token (tokens.css / Tailwind theme) instead of a hex colour.' },
        { selector: "Literal[value=/\\brgba?\\(/]", message: 'Use a design token instead of an rgb()/rgba() colour.' }],
      // Base components come from components/ui/*, icons from lucide-react, and nothing talks to
      // Tauri, a socket or a database directly.
      'no-restricted-imports': restrictedImports(),
      'no-restricted-globals': ['error',
        { name: 'fetch', message: USE_BRIDGE },
        { name: 'XMLHttpRequest', message: USE_BRIDGE },
        { name: 'WebSocket', message: USE_BRIDGE },
        { name: 'EventSource', message: USE_BRIDGE }]
    }
  },
  {
    files: BRIDGE_FILES,
    rules: { 'no-restricted-imports': restrictedImports({ tauri: true }) }
  },
  {
    // components/ui is where Radix is wired into base components; everything else builds on those.
    files: ['src/components/ui/**'],
    rules: { 'no-restricted-imports': restrictedImports({ radix: true }) }
  },
  {
    files: ['src/**/*.test.{ts,tsx}', 'src/test-setup.ts'],
    rules: { 'no-restricted-syntax': 'off', '@typescript-eslint/no-explicit-any': 'off' }
  }
);
