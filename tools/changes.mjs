// Reads what each version brings, from CHANGELOG.md or from its Spanish list.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

/** Each version, newest first, with its section as it is written and its lines one by one, the way
 *  the update window shows them. */
export const changes = file => readFileSync(join(import.meta.dirname, '..', file), 'utf8').split(/^## /m).slice(1).map(part => ({
  version: part.split(/\s/, 1)[0],
  text: part.split('\n').slice(1).join('\n').trim(),
  lines: (part.match(/^- .+(?:\n  .+)*/gm) ?? []).map(line => line.slice(2).replace(/\n +/g, ' ')),
}));
