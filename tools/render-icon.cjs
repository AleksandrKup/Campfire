// Development-only: node tools/render-icon.cjs [path to @resvg/resvg-js].
// Generated assets are committed; app users and normal builds do not need Node.
const fs = require('node:fs');
const path = require('node:path');
const { Resvg } = require(process.argv[2] || '@resvg/resvg-js');
const root = path.resolve(__dirname, '..', 'assets');
const svg = fs.readFileSync(path.join(root, 'Campfire.svg'), 'utf8');
const sizes = [16, 24, 32, 48, 64, 128, 256];
const frames = sizes.map(size => new Resvg(svg, {fitTo:{mode:'width',value:size}}).render().asPng());
const header = Buffer.alloc(6 + 16 * sizes.length);
header.writeUInt16LE(1, 2); header.writeUInt16LE(sizes.length, 4);
let offset = header.length;
for (let i = 0; i < sizes.length; i++) {
  const entry = 6 + i * 16;
  header[entry] = sizes[i] % 256; header[entry+1] = sizes[i] % 256;
  header.writeUInt16LE(1, entry+4); header.writeUInt16LE(32, entry+6);
  header.writeUInt32LE(frames[i].length, entry+8); header.writeUInt32LE(offset, entry+12);
  offset += frames[i].length;
}
fs.writeFileSync(path.join(root, 'Campfire.ico'), Buffer.concat([header, ...frames]));
fs.writeFileSync(path.join(root, 'Campfire.png'), frames.at(-1));
const icon = new Resvg(svg, {fitTo:{mode:'width',value:64}}).render();
fs.writeFileSync(path.join(root, 'Campfire.rgba'), icon.pixels);
