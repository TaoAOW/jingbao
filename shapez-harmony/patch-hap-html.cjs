const fs = require('node:fs');
const zlib = require('node:zlib');
const hap = 'E:/晶胞/shapez-harmony/shapez-unsigned.hap';
const html = fs.readFileSync('E:/晶胞/shapez-harmony/shapez.html');
const buf = fs.readFileSync(hap);

function parseZip(b) {
  let e = -1;
  for (let i = b.length - 22; i >= Math.max(0, b.length - 22 - 65535); i--) if (b.readUInt32LE(i) === 0x06054b50) { e = i; break; }
  if (e < 0) throw new Error('EOCD not found');
  const count = b.readUInt16LE(e + 10), cd = b.readUInt32LE(e + 16);
  const entries = []; let p = cd;
  for (let i = 0; i < count; i++) {
    if (b.readUInt32LE(p) !== 0x02014b50) throw new Error('bad central header');
    const x = {
      versionMadeBy: b.readUInt16LE(p + 4), versionNeeded: b.readUInt16LE(p + 6), flags: b.readUInt16LE(p + 8),
      method: b.readUInt16LE(p + 10), modTime: b.readUInt16LE(p + 12), modDate: b.readUInt16LE(p + 14), crc: b.readUInt32LE(p + 16),
      compSize: b.readUInt32LE(p + 20), uncompSize: b.readUInt32LE(p + 24), diskStart: b.readUInt16LE(p + 34),
      intAttr: b.readUInt16LE(p + 36), extAttr: b.readUInt32LE(p + 38),
    };
    const nl = b.readUInt16LE(p + 28), el = b.readUInt16LE(p + 30), cl = b.readUInt16LE(p + 32), lo = b.readUInt32LE(p + 42);
    x.nameBuf = b.subarray(p + 46, p + 46 + nl); x.name = x.nameBuf.toString('utf8');
    x.cextra = b.subarray(p + 46 + nl, p + 46 + nl + el); x.ccomment = b.subarray(p + 46 + nl + el, p + 46 + nl + el + cl);
    if (b.readUInt32LE(lo) !== 0x04034b50) throw new Error('bad local header');
    const ln = b.readUInt16LE(lo + 26), le = b.readUInt16LE(lo + 28), ls = lo + 30 + ln + le;
    x.lextra = b.subarray(lo + 30 + ln, lo + 30 + ln + le); x.data = b.subarray(ls, ls + x.compSize);
    if (x.method !== 0 || b.readUInt16LE(lo + 8) !== 0) throw new Error('non-stored entry ' + x.name);
    if (x.data.length !== x.uncompSize) throw new Error('size mismatch ' + x.name);
    entries.push(x); p += 46 + nl + el + cl;
  }
  return entries;
}

function buildZip(entries) {
  const parts = [], central = []; let offset = 0;
  for (const x of entries) {
    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0); local.writeUInt16LE(x.versionNeeded, 4); local.writeUInt16LE(x.flags, 6); local.writeUInt16LE(0, 8);
    local.writeUInt16LE(x.modTime, 10); local.writeUInt16LE(x.modDate, 12); local.writeUInt32LE(x.crc, 14);
    local.writeUInt32LE(x.data.length, 18); local.writeUInt32LE(x.data.length, 22); local.writeUInt16LE(x.nameBuf.length, 26); local.writeUInt16LE(x.lextra.length, 28);
    parts.push(local, x.nameBuf, x.lextra, x.data);
    const cen = Buffer.alloc(46);
    cen.writeUInt32LE(0x02014b50, 0); cen.writeUInt16LE(x.versionMadeBy, 4); cen.writeUInt16LE(x.versionNeeded, 6); cen.writeUInt16LE(x.flags, 8);
    cen.writeUInt16LE(0, 10); cen.writeUInt16LE(x.modTime, 12); cen.writeUInt16LE(x.modDate, 14); cen.writeUInt32LE(x.crc, 16);
    cen.writeUInt32LE(x.data.length, 20); cen.writeUInt32LE(x.data.length, 24); cen.writeUInt16LE(x.nameBuf.length, 28); cen.writeUInt16LE(x.cextra.length, 30);
    cen.writeUInt16LE(x.ccomment.length, 32); cen.writeUInt16LE(x.diskStart, 34); cen.writeUInt16LE(x.intAttr, 36); cen.writeUInt32LE(x.extAttr, 38); cen.writeUInt32LE(offset, 42);
    central.push(cen, x.nameBuf, x.cextra, x.ccomment);
    offset += 30 + x.nameBuf.length + x.lextra.length + x.data.length;
  }
  const cd = Buffer.concat(central), eo = Buffer.alloc(22);
  eo.writeUInt32LE(0x06054b50, 0); eo.writeUInt16LE(entries.length, 8); eo.writeUInt16LE(entries.length, 10); eo.writeUInt32LE(cd.length, 12); eo.writeUInt32LE(offset, 16);
  parts.push(cd, eo);
  return Buffer.concat(parts);
}

const entries = parseZip(buf);
const target = entries.find(x => x.name === 'resources/rawfile/index.html');
if (!target) throw new Error('index.html entry not found');
target.data = html; target.crc = zlib.crc32(html) >>> 0; target.compSize = target.uncompSize = html.length;
const modEntry = entries.find(x => x.name === 'module.json');
if (!modEntry) throw new Error('module.json entry not found');
const mod = JSON.parse(modEntry.data.toString('utf8'));
mod.module.requestPermissions = mod.module.requestPermissions || [];
if (!mod.module.requestPermissions.some(x => x.name === 'ohos.permission.INTERNET')) {
  mod.module.requestPermissions.push({ name: 'ohos.permission.INTERNET' });
}
const modBuf = Buffer.from(JSON.stringify(mod), 'utf8');
modEntry.data = modBuf; modEntry.crc = zlib.crc32(modBuf) >>> 0; modEntry.compSize = modEntry.uncompSize = modBuf.length;
fs.writeFileSync('E:/晶胞/shapez-harmony/shapez-unsigned.new.hap', buildZip(entries));
console.log('wrote shapez-unsigned.new.hap with index.html bytes', html.length);
