/** The Node.js features that tests use; the app itself has no Node.js types. */
declare module 'node:fs' {
  export function readFileSync(path: string, encoding: 'utf8'): string
}

interface ImportMeta {
  readonly dirname: string
}
