// Development-only: node tools/render-icon.cjs [path to @resvg/resvg-js].
// Generated assets are committed; app users and normal builds do not need Node.
const filesystem = require('node:fs');
const filesystemPath = require('node:path');
const { Resvg } = require(process.argv[2] || '@resvg/resvg-js');
const assetsDirectory = filesystemPath.resolve(__dirname, '..', 'assets');
const vectorSource = filesystem.readFileSync(filesystemPath.join(assetsDirectory, 'Campfire.svg'), 'utf8');
const iconSizes = [16, 24, 32, 48, 64, 128, 256];
const imageFrames = iconSizes.map(size => new Resvg(vectorSource, {
  fitTo: { mode: 'width', value: size },
}).render().asPng());
const directoryHeaderBytes = 6;
const directoryEntryBytes = 16;
const iconHeader = Buffer.alloc(directoryHeaderBytes + directoryEntryBytes * iconSizes.length);
iconHeader.writeUInt16LE(1, 2);
iconHeader.writeUInt16LE(iconSizes.length, 4);
let imageOffset = iconHeader.length;
for (let frameIndex = 0; frameIndex < iconSizes.length; frameIndex++) {
  const entryOffset = directoryHeaderBytes + frameIndex * directoryEntryBytes;
  // A zero width/height byte represents a 256-pixel ICO image.
  iconHeader[entryOffset] = iconSizes[frameIndex] % 256;
  iconHeader[entryOffset + 1] = iconSizes[frameIndex] % 256;
  iconHeader.writeUInt16LE(1, entryOffset + 4);
  iconHeader.writeUInt16LE(32, entryOffset + 6);
  iconHeader.writeUInt32LE(imageFrames[frameIndex].length, entryOffset + 8);
  iconHeader.writeUInt32LE(imageOffset, entryOffset + 12);
  imageOffset += imageFrames[frameIndex].length;
}
filesystem.writeFileSync(filesystemPath.join(assetsDirectory, 'Campfire.ico'), Buffer.concat([iconHeader, ...imageFrames]));
filesystem.writeFileSync(filesystemPath.join(assetsDirectory, 'Campfire.png'), imageFrames.at(-1));
const applicationIcon = new Resvg(vectorSource, { fitTo: { mode: 'width', value: 64 } }).render();
filesystem.writeFileSync(filesystemPath.join(assetsDirectory, 'Campfire.rgba'), applicationIcon.pixels);
