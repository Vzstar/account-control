#!/usr/bin/env node
import { performance } from 'node:perf_hooks';
import type { CardRenderResponse } from '@account-control/shared-types';
import { renderCardDeck } from './renderer.js';
import { parseCardRenderRequest } from './validation.js';

async function readAllStdin(): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of process.stdin) {
    chunks.push(typeof chunk === 'string' ? Buffer.from(chunk, 'utf8') : chunk);
  }
  return Buffer.concat(chunks).toString('utf8');
}

function writeResponse(response: CardRenderResponse): void {
  process.stdout.write(`${JSON.stringify(response)}\n`);
}

async function main(): Promise<void> {
  const startedAt = performance.now();
  const rawInput = (await readAllStdin()).replace(/^\uFEFF/, '');

  if (rawInput.trim().length === 0) {
    writeResponse({
      ok: false,
      render_duration_ms: Math.max(1, Math.round(performance.now() - startedAt)),
      rendered_files: [],
      error: {
        code: 'invalid_input',
        message: 'Empty stdin payload; expected one UTF-8 JSON object',
      },
    });
    return;
  }

  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(rawInput);
  } catch (err: unknown) {
    writeResponse({
      ok: false,
      render_duration_ms: Math.max(1, Math.round(performance.now() - startedAt)),
      rendered_files: [],
      error: {
        code: 'invalid_input',
        message: `Invalid JSON on stdin: ${err instanceof Error ? err.message : String(err)}`,
      },
    });
    return;
  }

  const parsedRequest = parseCardRenderRequest(parsedJson);
  if (!parsedRequest.ok) {
    writeResponse({
      ok: false,
      render_duration_ms: Math.max(1, Math.round(performance.now() - startedAt)),
      rendered_files: [],
      error: {
        code: 'invalid_input',
        message: parsedRequest.message,
      },
    });
    return;
  }

  const response = await renderCardDeck(parsedRequest.value);
  writeResponse(response);
}

main().catch((err: unknown) => {
  writeResponse({
    ok: false,
    render_duration_ms: 1,
    rendered_files: [],
    error: {
      code: 'invalid_input',
      message: err instanceof Error ? err.message : String(err),
    },
  });
});
