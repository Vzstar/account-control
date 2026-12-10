#!/usr/bin/env node
import { performance } from 'node:perf_hooks';
import {
  parseCardRenderRequest,
  renderCardDeck,
} from '@account-control/card-renderer';
import type {
  BrowserRunnerResponse,
  CardRenderResponse,
} from '@account-control/shared-types';
import { closeAllActiveSessions } from './backends.js';
import { makeFailureResponse, parseBrowserRunnerRequest } from './contracts.js';
import { executeBrowserRequest } from './operations.js';

async function readAllStdin(): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of process.stdin) {
    chunks.push(typeof chunk === 'string' ? Buffer.from(chunk, 'utf8') : chunk);
  }
  return Buffer.concat(chunks).toString('utf8').replace(/^\uFEFF/, '');
}

function writeJsonStdout(payload: CardRenderResponse | BrowserRunnerResponse): void {
  process.stdout.write(`${JSON.stringify(payload)}\n`);
}

let shuttingDown = false;
function installSignalHandlers(): void {
  const handleSignal = (signal: NodeJS.Signals): void => {
    if (shuttingDown) {
      return;
    }
    shuttingDown = true;
    void closeAllActiveSessions().finally(() => {
      const code = signal === 'SIGINT' ? 130 : 143;
      process.exit(code);
    });
  };
  process.on('SIGINT', handleSignal);
  process.on('SIGTERM', handleSignal);
}

async function runCardRender(): Promise<void> {
  const startedAt = performance.now();
  const rawInput = await readAllStdin();

  if (rawInput.trim().length === 0) {
    writeJsonStdout({
      ok: false,
      render_duration_ms: Math.max(1, Math.round(performance.now() - startedAt)),
      rendered_files: [],
      error: {
        code: 'invalid_input',
        message: 'Empty stdin payload; expected one UTF-8 JSON CardRenderRequest object',
      },
    });
    return;
  }

  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(rawInput);
  } catch (err: unknown) {
    writeJsonStdout({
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
    writeJsonStdout({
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
  writeJsonStdout(response);
}

async function runBrowser(): Promise<void> {
  const rawInput = await readAllStdin();

  if (rawInput.trim().length === 0) {
    writeJsonStdout(
      makeFailureResponse(
        'invalid_input',
        'Empty stdin payload; expected one UTF-8 JSON BrowserRunnerRequest object'
      )
    );
    return;
  }

  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(rawInput);
  } catch (err: unknown) {
    writeJsonStdout(
      makeFailureResponse(
        'invalid_input',
        `Invalid JSON on stdin: ${err instanceof Error ? err.message : String(err)}`
      )
    );
    return;
  }

  const parsedRequest = parseBrowserRunnerRequest(parsedJson);
  if (!parsedRequest.ok) {
    writeJsonStdout(makeFailureResponse('invalid_input', parsedRequest.message));
    return;
  }

  const response = await executeBrowserRequest(parsedRequest.value);
  writeJsonStdout(response);
}

async function main(): Promise<void> {
  installSignalHandlers();
  const subcommand = process.argv[2]?.trim();

  if (subcommand === 'card-render') {
    await runCardRender();
    return;
  }
  if (subcommand === 'browser') {
    await runBrowser();
    return;
  }

  writeJsonStdout(
    makeFailureResponse(
      'invalid_input',
      `Unknown or missing sidecar subcommand "${subcommand ?? ''}"; expected "card-render" or "browser"`
    )
  );
}

main().catch((err: unknown) => {
  const message = err instanceof Error ? err.message : String(err);
  const subcommand = process.argv[2]?.trim();
  if (subcommand === 'card-render') {
    writeJsonStdout({
      ok: false,
      render_duration_ms: 1,
      rendered_files: [],
      error: { code: 'invalid_input', message },
    });
  } else {
    writeJsonStdout(makeFailureResponse('transient_network', message));
  }
});
