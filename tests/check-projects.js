const { chromium } = require('playwright');

(async () => {
  const browser = await chromium.launch({
    headless: true,
    executablePath: 'C:\\Users\\29982\\AppData\\Local\\ms-playwright\\chromium-1223\\chrome-win64\\chrome.exe',
  });
  const page = await browser.newPage();
  await page.goto('http://localhost:3017', { waitUntil: 'networkidle' });

  // Find all project slugs from the chat links
  const slugs = await page.$$eval('a[href*="/projects/"][href$="/chat"]', els =>
    els.map(e => {
      const href = e.getAttribute('href');
      const parts = href.split('/');
      return parts[2]; // /projects/SLUG/chat
    })
  );
  console.log('Projects:', slugs);

  // Check which project has no worldbook
  for (const slug of slugs) {
    await page.goto(`http://localhost:3017/projects/${slug}`, { waitUntil: 'networkidle' });

    // Check stats
    const stats = await page.$$eval('.text-3xl.font-bold', els => els.map(e => e.textContent));
    console.log(`  ${slug}: 世界观=${stats[0] || '?'} 角色=${stats[1] || '?'} 叙事=${stats[2] || '?'} 记忆=${stats[3] || '?'}`);

    // Check if start button is available
    const btn = await page.$('button:has-text("生成开场")');
    if (btn) {
      const disabled = await btn.isDisabled();
      console.log(`    生成开场: ${disabled ? 'disabled' : 'AVAILABLE'}`);
    }
  }

  await browser.close();
  console.log('Done');
})();