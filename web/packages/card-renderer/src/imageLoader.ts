import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';

export interface LoadedImage {
  path: string;
  mimeType: 'image/png' | 'image/jpeg' | 'image/webp';
  dataUri: string;
  width: number;
  height: number;
}

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

export function readPngDimensions(buffer: Buffer): { width: number; height: number } {
  if (buffer.length < 24 || !buffer.subarray(0, 8).equals(PNG_SIGNATURE)) {
    throw new Error('Invalid PNG buffer: missing PNG signature or IHDR header');
  }
  const chunkType = buffer.subarray(12, 16).toString('ascii');
  if (chunkType !== 'IHDR') {
    throw new Error(`Invalid PNG buffer: expected IHDR chunk, found "${chunkType}"`);
  }
  const width = buffer.readUInt32BE(16);
  const height = buffer.readUInt32BE(20);
  return { width, height };
}

function readJpegDimensions(buffer: Buffer): { width: number; height: number } {
  let offset = 2;
  while (offset + 8 < buffer.length) {
    if (buffer[offset] !== 0xff) {
      offset += 1;
      continue;
    }
    const marker = buffer[offset + 1];
    if (marker === undefined) break;
    if (
      marker === 0xc0 ||
      marker === 0xc1 ||
      marker === 0xc2 ||
      marker === 0xc3
    ) {
      const height = buffer.readUInt16BE(offset + 5);
      const width = buffer.readUInt16BE(offset + 7);
      return { width, height };
    }
    const segmentLength = buffer.readUInt16BE(offset + 2);
    if (segmentLength < 2) break;
    offset += 2 + segmentLength;
  }
  return { width: 0, height: 0 };
}

export function loadCardImage(imagePath: string): LoadedImage {
  const resolved = resolve(imagePath);
  if (!existsSync(resolved)) {
    throw new Error(`Card image_path does not exist: "${resolved}"`);
  }
  const buffer = readFileSync(resolved);
  if (buffer.length < 12) {
    throw new Error(`Card image_path is empty or truncated: "${resolved}"`);
  }

  let mimeType: LoadedImage['mimeType'];
  let width = 0;
  let height = 0;

  if (buffer.subarray(0, 8).equals(PNG_SIGNATURE)) {
    mimeType = 'image/png';
    const dims = readPngDimensions(buffer);
    width = dims.width;
    height = dims.height;
  } else if (buffer[0] === 0xff && buffer[1] === 0xd8 && buffer[2] === 0xff) {
    mimeType = 'image/jpeg';
    const dims = readJpegDimensions(buffer);
    width = dims.width;
    height = dims.height;
  } else if (
    buffer.subarray(0, 4).toString('ascii') === 'RIFF' &&
    buffer.subarray(8, 12).toString('ascii') === 'WEBP'
  ) {
    mimeType = 'image/webp';
  } else {
    throw new Error(
      `Unsupported image format at "${resolved}". Expected PNG, JPEG, or WebP.`
    );
  }

  return {
    path: resolved,
    mimeType,
    dataUri: `data:${mimeType};base64,${buffer.toString('base64')}`,
    width,
    height,
  };
}
