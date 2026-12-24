import fs from 'node:fs';
import path from 'node:path';
import zlib from 'node:zlib';

const SRC = 'E:/晶胞/mindustry-ark/pkg/ArkLauncher-2.2.0-public-phone';
const OUT = 'E:/晶胞/mindustry-ark/patched';
const OLD = 'com.haohandc.arklauncher';
const NEW = process.argv[2] || 'io.localstudy.arklaunch1';
if (Buffer.byteLength(OLD) !== Buffer.byteLength(NEW)) throw new Error('bundle name length mismatch: ' + Buffer.byteLength(NEW));
fs.mkdirSync(OUT, { recursive: true });

function parseZip(buf) {
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 65535); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error('EOCD not found');
  const count = buf.readUInt16LE(eocd + 10);
  const cdOffset = buf.readUInt32LE(eocd + 16);
  const cdSize = buf.readUInt32LE(eocd + 12);
  const entries = [];
  let p = cdOffset;
  for (let i = 0; i < count; i++) {
    if (buf.readUInt32LE(p) !== 0x02014b50) throw new Error('bad central header');
    const versionMadeBy = buf.readUInt16LE(p + 4);
    const versionNeeded = buf.readUInt16LE(p + 6);
    const flags = buf.readUInt16LE(p + 8);
    const method = buf.readUInt16LE(p + 10);
    const modTime = buf.readUInt16LE(p + 12);
    const modDate = buf.readUInt16LE(p + 14);
    const crc = buf.readUInt32LE(p + 16);
    const compSize = buf.readUInt32LE(p + 20);
    const uncompSize = buf.readUInt32LE(p + 24);
    const nameLen = buf.readUInt16LE(p + 28);
    const extraLen = buf.readUInt16LE(p + 30);
    const commentLen = buf.readUInt16LE(p + 32);
    const diskStart = buf.readUInt16LE(p + 34);
    const intAttr = buf.readUInt16LE(p + 36);
    const extAttr = buf.readUInt32LE(p + 38);
    const localOffset = buf.readUInt32LE(p + 42);
    const nameBuf = buf.subarray(p + 46, p + 46 + nameLen);
    const name = nameBuf.toString('utf8');
    const cextra = buf.subarray(p + 46 + nameLen, p + 46 + nameLen + extraLen);
    const ccomment = buf.subarray(p + 46 + nameLen + extraLen, p + 46 + nameLen + extraLen + commentLen);
    if (buf.readUInt32LE(localOffset) !== 0x04034b50) throw new Error('bad local header for ' + name);
    const lFlags = buf.readUInt16LE(localOffset + 6);
    const lMethod = buf.readUInt16LE(localOffset + 8);
    const lNameLen = buf.readUInt16LE(localOffset + 26);
    const lExtraLen = buf.readUInt16LE(localOffset + 28);
    const lextra = buf.subarray(localOffset + 30 + lNameLen, localOffset + 30 + lNameLen + lExtraLen);
    const dataStart = localOffset + 30 + lNameLen + lExtraLen;
    if (method !== 0 || lMethod !== 0) throw new Error('unsupported compression in ' + name + ': ' + method);
    if (compSize !== uncompSize) throw new Error('stored size mismatch in ' + name);
    if (flags & 8 || lFlags & 8) throw new Error('data descriptor unsupported in ' + name);
    entries.push({ name, nameBuf, versionMadeBy, versionNeeded, flags, method, modTime, modDate, crc, compSize, uncompSize, diskStart, intAttr, extAttr, cextra, ccomment, lextra, data: buf.subarray(dataStart, dataStart + compSize) });
    p += 46 + nameLen + extraLen + commentLen;
  }
  return { entries, count };
}
function patchData(data) {
  const text = data.toString('latin1');
  const n = text.split(OLD).length - 1;
  if (!n) return { data, n: 0 };
  const out = Buffer.from(text.split(OLD).join(NEW), 'latin1');
  if (out.length !== data.length) throw new Error('unexpected length change');
  return { data: out, n };
}
function buildZip(entries) {
  const parts = [];
  const central = [];
  let offset = 0;
  for (const e of entries) {
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(e.versionNeeded, 4);
    local.writeUInt16LE(e.flags, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt16LE(e.modTime, 10);
    local.writeUInt16LE(e.modDate, 12);
    local.writeUInt32LE(e.crc, 14);
    local.writeUInt32LE(e.data.length, 18);
    local.writeUInt32LE(e.data.length, 22);
    local.writeUInt16LE(e.nameBuf.length, 26);
    local.writeUInt16LE(e.lextra.length, 28);
    parts.push(local, e.nameBuf, e.lextra, e.data);

    const cen = Buffer.alloc(46);
    cen.writeUInt32LE(0x02014b50, 0);
    cen.writeUInt16LE(e.versionMadeBy, 4);
    cen.writeUInt16LE(e.versionNeeded, 6);
    cen.writeUInt16LE(e.flags, 8);
    cen.writeUInt16LE(0, 10);
    cen.writeUInt16LE(e.modTime, 12);
    cen.writeUInt16LE(e.modDate, 14);
    cen.writeUInt32LE(e.crc, 16);
    cen.writeUInt32LE(e.data.length, 20);
    cen.writeUInt32LE(e.data.length, 24);
    cen.writeUInt16LE(e.nameBuf.length, 28);
    cen.writeUInt16LE(e.cextra.length, 30);
    cen.writeUInt16LE(e.ccomment.length, 32);
    cen.writeUInt16LE(e.diskStart, 34);
    cen.writeUInt16LE(e.intAttr, 36);
    cen.writeUInt32LE(e.extAttr, 38);
    cen.writeUInt32LE(offset, 42);
    central.push(cen, e.nameBuf, e.cextra, e.ccomment);
    offset += 30 + e.nameBuf.length + e.lextra.length + e.data.length;
  }
  const centralBuf = Buffer.concat(central);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);
  parts.push(centralBuf, eocd);
  return Buffer.concat(parts);
}
for (const file of fs.readdirSync(SRC).filter(f => /\.(hap|hsp)$/.test(f))) {
  const { entries } = parseZip(fs.readFileSync(path.join(SRC, file)));
  let total = 0;
  for (const e of entries) {
    const { data, n } = patchData(e.data);
    if (n) {
      e.data = data; e.crc = zlib.crc32(data) >>> 0; e.compSize = e.uncompSize = data.length;
      console.log(`${file}: patched ${e.name} (${n})`);
      total += n;
    }
  }
  if (!total) throw new Error('bundle name not found in ' + file);
  const outFile = path.join(OUT, file);
  fs.writeFileSync(outFile, buildZip(entries));
  console.log('wrote', outFile, fs.statSync(outFile).size);
}
