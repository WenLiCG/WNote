// Optional design export only. Run with Node and sharp available outside the Rust build.
const fs = require('node:fs');
const path = require('node:path');
const sharp = require('sharp');
const { designs, svg } = require('./artwork.cjs');

const output = path.resolve(__dirname, '../../dist/QiNote-W-five');
const sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

// Match assets/qinote.ico: ICONDIR + ten ICONDIRENTRY records + RGBA PNG data.
function icon(frames) {
  const dir = Buffer.alloc(6 + 16 * frames.length);
  dir.writeUInt16LE(1, 2);
  dir.writeUInt16LE(frames.length, 4);
  let offset = dir.length;
  frames.forEach((frame, i) => {
    const p = 6 + 16 * i;
    dir[p] = dir[p + 1] = sizes[i] === 256 ? 0 : sizes[i];
    dir.writeUInt16LE(1, p + 4);
    dir.writeUInt16LE(32, p + 6);
    dir.writeUInt32LE(frame.length, p + 8);
    dir.writeUInt32LE(offset, p + 12);
    offset += frame.length;
  });
  return Buffer.concat([dir, ...frames]);
}

async function exportTheme(design, theme) {
  const base = path.join(output, design.id, theme);
  const normal = svg(design, theme === 'dark', false);
  const small = svg(design, theme === 'dark', true);
  fs.writeFileSync(base + '.svg', normal);
  fs.writeFileSync(base + '-small.svg', small);
  const render = async size => {
    const source = svg(design, theme === 'dark', size < 32, size);
    // Draw the pixel design directly to the target grid. All others use supersampling.
    const density = design.id === 'E-Pixel' ? 72 * size / 256 : 288;
    return sharp(Buffer.from(source), { density }).resize(size).ensureAlpha()
      .png({ compressionLevel: 9 }).toBuffer();
  };
  const frames = await Promise.all(sizes.map(render));
  const ico = icon(frames);
  const png = await render(1024);
  fs.writeFileSync(base + '.ico', ico);
  fs.writeFileSync(base + '.png', png);
  // The comparison sheet displays exactly the bytes stored in the ICO.
  const assets = { svg: 'data:image/svg+xml;base64,' + Buffer.from(normal).toString('base64'),
    ico: 'data:image/x-icon;base64,' + ico.toString('base64'),
    png: 'data:image/png;base64,' + png.toString('base64') };
  sizes.forEach((size, i) => {
    if (size <= 64 || size === 256) assets[size] = 'data:image/png;base64,' + frames[i].toString('base64');
  });
  return assets;
}

async function main() {
  const catalog = [];
  for (const design of designs) {
    fs.mkdirSync(path.join(output, design.id), { recursive: true });
    const light = await exportTheme(design, 'light');
    const dark = await exportTheme(design, 'dark');
    catalog.push({ id: design.id, name: design.name, light, dark });
  }
  const template = fs.readFileSync(path.join(__dirname, 'preview.html'), 'utf8');
  fs.writeFileSync(path.join(output, 'preview.html'), template.replace('/* catalog */[]', JSON.stringify(catalog)));
  console.log(output);
}

main().catch(error => { console.error(error); process.exitCode = 1; });
