from __future__ import annotations

import asyncio
import sys
from typing import TextIO

from pydantic import ValidationError

from xhs_browser_runner.contracts import (
    RunnerErrorCode,
    RunnerRequest,
    RunnerResponse,
)
from xhs_browser_runner.operations import execute_request


def parse_request_json(raw_json: str) -> tuple[RunnerRequest | None, RunnerResponse | None]:
    stripped = raw_json.strip()
    if not stripped:
        return None, RunnerResponse.failure(
            RunnerErrorCode.INVALID_INPUT,
            "Empty stdin payload; expected one UTF-8 JSON RunnerRequest object",
        )
    try:
        request = RunnerRequest.model_validate_json(stripped)
        return request, None
    except ValidationError as exc:
        return None, RunnerResponse.failure(
            RunnerErrorCode.INVALID_INPUT,
            f"Invalid RunnerRequest: {exc}",
        )


def run_stdio(stdin: TextIO | None = None, stdout: TextIO | None = None) -> int:
    in_stream = stdin if stdin is not None else sys.stdin
    out_stream = stdout if stdout is not None else sys.stdout

    if hasattr(in_stream, "reconfigure"):
        in_stream.reconfigure(encoding="utf-8")
    if hasattr(out_stream, "reconfigure"):
        out_stream.reconfigure(encoding="utf-8")

    raw_input = in_stream.read()
    request, parse_error = parse_request_json(raw_input)
    if parse_error is not None:
        response = parse_error
    else:
        assert request is not None
        response = asyncio.run(execute_request(request))

    out_stream.write(response.model_dump_json())
    out_stream.write("\n")
    out_stream.flush()
    return 0


def main() -> None:
    raise SystemExit(run_stdio())
