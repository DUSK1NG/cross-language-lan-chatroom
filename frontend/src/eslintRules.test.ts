import { ESLint } from 'eslint';
import { describe, expect, it } from 'vitest';

const eslint = new ESLint();

type Rule = 'no-restricted-imports' | 'no-restricted-globals' | 'no-restricted-syntax';

/**
 * Messages from the restriction rules when `source` is linted as if it lived at `path`.
 * The real config is used, so file based exemptions apply exactly as they do for a saved file.
 */
async function restrictions(rule: Rule, path: string, source: string) {
  const [result] = await eslint.lintText(source, { filePath: path });
  return result.messages.filter((message) => message.ruleId === rule).map((message) => message.message);
}

const importFrom = (name: string) => `import { value } from '${name}';`;

describe('frontend lint boundaries', () => {
  it('allows Tauri calls only in the two bridge files', async () => {
    const source = importFrom('@tauri-apps/api/core');
    expect(await restrictions('no-restricted-imports', 'src/components/Example.tsx', source))
      .toEqual([expect.stringContaining('bridge')]);
    expect(await restrictions('no-restricted-imports', 'src/bridge/chatBridge.ts', source)).toEqual([]);
    expect(await restrictions('no-restricted-imports', 'src/app/runtimeBridge.ts', importFrom('@tauri-apps/api/event'))).toEqual([]);
  });

  it('keeps network, file and database access in Rust, inside the bridge files too', async () => {
    for (const name of ['@tauri-apps/plugin-http', '@tauri-apps/plugin-sql', '@tauri-apps/plugin-fs', 'node:fs', 'tls', 'ws', 'better-sqlite3']) {
      expect(await restrictions('no-restricted-imports', 'src/components/Example.tsx', importFrom(name)), name).toHaveLength(1);
    }
    for (const bridgeFile of ['src/bridge/chatBridge.ts', 'src/app/runtimeBridge.ts']) {
      for (const name of ['@tauri-apps/plugin-http', '@tauri-apps/plugin-sql', '@tauri-apps/plugin-fs', 'better-sqlite3']) {
        expect(await restrictions('no-restricted-imports', bridgeFile, importFrom(name)), `${bridgeFile} -> ${name}`).toHaveLength(1);
      }
    }
  });

  it('keeps direct network calls out of the frontend', async () => {
    for (const call of ['fetch', 'XMLHttpRequest', 'WebSocket', 'EventSource']) {
      expect(await restrictions('no-restricted-globals', 'src/components/Example.tsx', `new ${call}('https://example.com');`), call)
        .toEqual([expect.stringContaining('bridge')]);
    }
    expect(await restrictions('no-restricted-globals', 'src/components/Example.tsx', 'const address = window.location.href;')).toEqual([]);
  });

  it('builds on the base components and on lucide icons', async () => {
    const radix = importFrom('@radix-ui/react-dialog');
    expect(await restrictions('no-restricted-imports', 'src/components/sidebar/FilterTabs.tsx', radix))
      .toEqual([expect.stringContaining('components/ui')]);
    expect(await restrictions('no-restricted-imports', 'src/components/ui/dialog.tsx', radix)).toEqual([]);

    expect(await restrictions('no-restricted-imports', 'src/components/Example.tsx', importFrom('react-icons/fa')))
      .toEqual([expect.stringContaining('lucide-react')]);
    expect(await restrictions('no-restricted-imports', 'src/components/Example.tsx', importFrom('lucide-react'))).toEqual([]);
  });

  it('rejects colour literals in components but not in tests', async () => {
    expect(await restrictions('no-restricted-syntax', 'src/components/Example.tsx', 'export const danger = "#C4453A";'))
      .toEqual([expect.stringContaining('design token')]);
    expect(await restrictions('no-restricted-syntax', 'src/components/Example.tsx', 'export const divider = "rgba(0,0,0,0.10)";'))
      .toEqual([expect.stringContaining('design token')]);
    expect(await restrictions('no-restricted-syntax', 'src/components/Example.tsx', 'export const role = "#main";')).toEqual([]);
    expect(await restrictions('no-restricted-syntax', 'src/components/Example.test.ts', 'export const danger = "#C4453A";')).toEqual([]);
  });
});
