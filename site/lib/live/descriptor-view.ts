// The types pane's JSON view (lib/live/app.tsx): the statement's descriptor in Reylo Type Defs, as `reylo analyze` and `analyze()` write it, less the statement it echoes and the URL of its format, which the view links under it, laid out as the inference cards lay out theirs (lib/descriptor-json.ts).
import type { StatementDescriptor } from '../../../spec/index.ts';
import { jsonDocument } from '../descriptor-json.ts';
import { TYPE_WIDTH } from './analyze.ts';

export function descriptorJson({ $schema: _schema, sql: _sql, ...rest }: StatementDescriptor): string {
  return jsonDocument(rest as unknown as Parameters<typeof jsonDocument>[0], TYPE_WIDTH);
}
