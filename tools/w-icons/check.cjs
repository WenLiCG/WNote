// Optional local check after export.cjs. Uses Playwright and the installed Edge.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { chromium } = require('playwright');
const { designs } = require('./artwork.cjs');

const root = path.resolve(__dirname, '../../dist/QiNote-W-five');
const sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

function verifyIcon(file) {
  const ico = fs.readFileSync(file);
  assert.equal(ico.readUInt32LE(0), 0x10000);
  assert.equal(ico.readUInt16LE(4), sizes.length);
  let offset = 6 + sizes.length * 16;
  sizes.forEach((size, i) => {
    const p = 6 + 16 * i;
    assert.equal(ico[p] || 256, size);
    assert.equal(ico[p + 1] || 256, size);
    assert.equal(ico.readUInt16LE(p + 6), 32);
    assert.equal(ico.readUInt32LE(p + 12), offset);
    assert.equal(ico.toString('hex', offset, offset + 8), '89504e470d0a1a0a');
    assert.equal(ico.readUInt32BE(offset + 16), size);
    assert.equal(ico.readUInt32BE(offset + 20), size);
    assert.equal(ico[offset + 25], 6); // RGBA
    offset += ico.readUInt32LE(p + 8);
  });
  assert.equal(offset, ico.length);
}

async function check() {
  for (const { id } of designs) {
    for (const theme of ['light', 'dark']) verifyIcon(path.join(root, id, theme + '.ico'));
  }
  const browser = await chromium.launch({ channel: 'msedge', headless: true });
  try {
    const page = await browser.newPage({ viewport: { width: 1375, height: 780 } });
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(pathToFileURL(path.join(root, 'preview.html')).href);
    const samples = page.locator('.sample');
    assert.equal(await samples.count(), designs.length * 2);
    const checkLayout = async () => {
      const overflows = await page.evaluate(async () => {
        await Promise.all(Array.from(document.images, img => img.decode()));
        return [document.documentElement, ...document.querySelectorAll('.sample,.pair>section')]
          .filter(el => el.scrollWidth > el.clientWidth + 1).length;
      });
      assert.equal(overflows, 0);
    };
    await checkLayout();
    await page.screenshot({ path: path.join(root, 'preview.png'), fullPage: true });
    for (let i = 0; i < designs.length; i++) {
      const button = samples.nth(2 * i);
      await button.focus();
      await page.keyboard.press('Enter');
      assert(await page.locator('dialog').isVisible());
      await checkLayout();
      const links = page.locator('nav a');
      assert.equal(await links.count(), 6);
      for (let j = 0; j < 6; j++) {
        const ext = ['svg', 'png', 'ico'][j % 3];
        const file = (j < 3 ? 'light.' : 'dark.') + ext;
        const data = fs.readFileSync(path.join(root, designs[i].id, file));
        const href = await links.nth(j).getAttribute('href');
        assert(data.equals(Buffer.from(href.split(',')[1], 'base64')));
      }
      await page.keyboard.press('Escape');
      assert(await button.evaluate(b => document.activeElement === b));
    }
    for (const width of [1080, 901, 768, 641, 390, 320]) {
      await page.setViewportSize({ width, height: 800 });
      await samples.nth(1).click();
      await checkLayout();
      await page.locator('.close').click();
    }
    assert.deepEqual(errors, []);
    console.log('ICO frames, offline preview and embedded files passed.');
  } finally {
    await browser.close();
  }
}

check().catch(error => { console.error(error); process.exitCode = 1; });
