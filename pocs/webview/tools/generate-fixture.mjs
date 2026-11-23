import { mkdirSync, writeFileSync } from "node:fs";
import { deflateSync } from "node:zlib";

function chunk(type, data) {
  const content = Buffer.concat([Buffer.from(type), data]);
  const length = Buffer.alloc(4);
  length.writeUInt32BE(data.length);
  let crc = 0xffffffff;
  for (const byte of content) {
    crc ^= byte;
    for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
  }
  const checksum = Buffer.alloc(4);
  checksum.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
  return Buffer.concat([length, content, checksum]);
}

function landscape(width, height) {
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width);
  header.writeUInt32BE(height, 4);
  header[8] = 8;
  header[9] = 2;
  const rows = Buffer.alloc((width * 3 + 1) * height);
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const u = x / width;
      const v = y / height;
      const hill = 0.8 + Math.abs(u - 0.28) * 0.52;
      const distantHill = 0.66 + Math.abs(u - 0.71) * 0.5;
      const isSun = Math.hypot(u - 0.68, (v - 0.32) * 0.68) < 0.10;
      const color = v > hill ? [22, 61, 52]
        : v > distantHill ? [85, 121, 109]
        : isSun ? [248, 199, 123] : [172, 211, 214];
      rows.set(color, y * (width * 3 + 1) + 1 + x * 3);
    }
  }
  return Buffer.concat([
    Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
    chunk("IHDR", header), chunk("IDAT", deflateSync(rows)), chunk("IEND", Buffer.alloc(0)),
  ]);
}

const fixtures = new URL("../src-tauri/fixtures/", import.meta.url);
const icons = new URL("../src-tauri/icons/", import.meta.url);
mkdirSync(fixtures, { recursive: true });
mkdirSync(icons, { recursive: true });
writeFileSync(new URL("synthetic.png", fixtures), landscape(96, 64));
const icon = landscape(32, 32);
const icoHeader = Buffer.from([0, 0, 1, 0, 1, 0, 32, 32, 0, 0, 1, 0, 24, 0, 0, 0, 0, 0, 22, 0, 0, 0]);
icoHeader.writeUInt32LE(icon.length, 14);
writeFileSync(new URL("icon.ico", icons), Buffer.concat([icoHeader, icon]));
