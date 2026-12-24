import fs from 'node:fs';
import zlib from 'node:zlib';

// Change only the runtime/game ability orientation; the launcher entry page stays portrait.
const FILE = 'E:/晶胞/mindustry-ark/patched/runtime-public-unsigned.hap';

function parseZip(buf) {
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 65535); i--) {
    if (buf.readUInt32LE(i) === 0x06054b50) { eocd = i; break; }
  }
  if (eocd < 0) throw new Error('EOCD not found');
  const count = buf.readUInt16LE(eocd + 10);
  const cdOffset = buf.readUInt32LE(eocd + 16);
  const entries = [];
  let p = cdOffset;
  for (let i = 0; i < count; i++) {
    if (buf.readUInt32LE(p) !== 0x02014b50) throw new Error('bad central header');
    const e = {
      versionMadeBy: buf.readUInt16LE(p + 4), versionNeeded: buf.readUInt16LE(p + 6),
      flags: buf.readUInt16LE(p + 8), method: buf.readUInt16LE(p + 10),
      modTime: buf.readUInt16LE(p + 12), modDate: buf.readUInt16LE(p + 14),
      crc: buf.readUInt32LE(p + 16), compSize: buf.readUInt32LE(p + 20), uncompSize: buf.readUInt32LE(p + 24),
      diskStart: buf.readUInt16LE(p + 34), intAttr: buf.readUInt16LE(p + 36), extAttr: buf.readUInt32LE(p + 38),
    };
    const nameLen = buf.readUInt16LE(p + 28), extraLen = buf.readUInt16LE(p + 30), commentLen = buf.readUInt16LE(p + 32);
    e.nameBuf = buf.subarray(p + 46, p + 46 + nameLen);
    e.cextra = buf.subarray(p + 46 + nameLen, p + 46 + nameLen + extraLen);
    e.ccomment = buf.subarray(p + 46 + nameLen + extraLen, p + 46 + nameLen + extraLen + commentLen);
    e.name = e.nameBuf.toString('utf8');
    const localOffset = buf.readUInt32LE(p + 42);
    if (buf.readUInt32LE(localOffset) !== 0x04034b50) throw new Error('bad local header');
    const lFlags = buf.readUInt16LE(localOffset + 6);
    const lMethod = buf.readUInt16LE(localOffset + 8);
    const lNameLen = buf.readUInt16LE(localOffset + 26), lExtraLen = buf.readUInt16LE(localOffset + 28);
    e.lextra = buf.subarray(localOffset + 30 + lNameLen, localOffset + 30 + lNameLen + lExtraLen);
    if (e.method !== 0 || lMethod !== 0) throw new Error('unsupported compression method for ' + e.name);
    if (e.flags & 8 || lFlags & 8) throw new Error('data descriptor unsupported');
    const dataStart = localOffset + 30 + lNameLen + lExtraLen;
    e.data = buf.subarray(dataStart, dataStart + e.compSize);
    if (e.data.length !== e.uncompSize) throw new Error('stored size mismatch for ' + e.name);
    entries.push(e);
    p += 46 + nameLen + extraLen + commentLen;
  }
  return entries;
}

function buildZip(entries) {
  const parts = []; const central = []; let offset = 0;
  for (const e of entries) {
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0); local.writeUInt16LE(e.versionNeeded, 4); local.writeUInt16LE(e.flags, 6);
    local.writeUInt16LE(0, 8); local.writeUInt16LE(e.modTime, 10); local.writeUInt16LE(e.modDate, 12);
    local.writeUInt32LE(e.crc, 14); local.writeUInt32LE(e.data.length, 18); local.writeUInt32LE(e.data.length, 22);
    local.writeUInt16LE(e.nameBuf.length, 26); local.writeUInt16LE(e.lextra.length, 28);
    parts.push(local, e.nameBuf, e.lextra, e.data);

    const cen = Buffer.alloc(46);
    cen.writeUInt32LE(0x02014b50, 0); cen.writeUInt16LE(e.versionMadeBy, 4); cen.writeUInt16LE(e.versionNeeded, 6);
    cen.writeUInt16LE(e.flags, 8); cen.writeUInt16LE(0, 10); cen.writeUInt16LE(e.modTime, 12); cen.writeUInt16LE(e.modDate, 14);
    cen.writeUInt32LE(e.crc, 16); cen.writeUInt32LE(e.data.length, 20); cen.writeUInt32LE(e.data.length, 24);
    cen.writeUInt16LE(e.nameBuf.length, 28); cen.writeUInt16LE(e.cextra.length, 30); cen.writeUInt16LE(e.ccomment.length, 32);
    cen.writeUInt16LE(e.diskStart, 34); cen.writeUInt16LE(e.intAttr, 36); cen.writeUInt32LE(e.extAttr, 38); cen.writeUInt32LE(offset, 42);
    central.push(cen, e.nameBuf, e.cextra, e.ccomment);
    offset += 30 + e.nameBuf.length + e.lextra.length + e.data.length;
  }
  const centralBuf = Buffer.concat(central);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0); eocd.writeUInt16LE(entries.length, 8); eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralBuf.length, 12); eocd.writeUInt32LE(offset, 16);
  parts.push(centralBuf, eocd);
  return Buffer.concat(parts);
}

const buf = fs.readFileSync(FILE);
const entries = parseZip(buf);
const mj = entries.find(e => e.name === 'module.json');
if (!mj) throw new Error('module.json not found');
const moduleJson = JSON.parse(mj.data.toString('utf8'));
const ability = moduleJson.module.abilities && moduleJson.module.abilities[0];
if (!ability || ability.name !== 'GameAbility') throw new Error('GameAbility not found');
const before = ability.orientation || '(unspecified)';
ability.orientation = 'landscape';
const newData = Buffer.from(JSON.stringify(moduleJson), 'utf8');
mj.data = newData; mj.uncompSize = mj.compSize = newData.length; mj.crc = zlib.crc32(newData) >>> 0;
fs.writeFileSync(FILE, buildZip(entries));
console.log('runtime GameAbility orientation:', before, '->', ability.orientation, '| module.json bytes', mj.data.length);
