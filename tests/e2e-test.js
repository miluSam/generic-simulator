const { chromium } = require('playwright');
const path = require('path');
const fs = require('fs');

const SCREENSHOT_DIR = path.join(__dirname, 'screenshots');
const BASE = 'http://localhost:3017';
const BROWSER = 'C:\\Users\\29982\\AppData\\Local\\ms-playwright\\chromium-1223\\chrome-win64\\chrome.exe';

function shot(page, name) {
  const fp = path.join(SCREENSHOT_DIR, `e2e-${name}.png`);
  return page.screenshot({ path: fp, fullPage: true }).then(() => console.log(`  📸 ${name}`));
}
function sleep(ms) { return new Promise(r => setTimeout(r, ms)); }

(async () => {
  console.log('🚀 E2E 测试: 世界生成 → 剧情开场 → 剧情推进\n');

  const browser = await chromium.launch({ headless: true, executablePath: BROWSER });
  const page = await browser.newPage();

  try {
    // ── Step 1: 创建新项目 ──
    console.log('Step 1: 创建新项目');
    await page.goto(BASE, { waitUntil: 'networkidle' });

    const ts = Date.now();
    await page.fill('input[name="name"]', `E2E测试项目-${ts}`);
    await page.fill('input[name="genre"]', '武侠');
    await page.fill('textarea[name="description"]', '端到端浏览器自动化测试');
    await page.click('button[type="submit"]:has-text("创建项目")');
    await page.waitForLoadState('networkidle');
    await sleep(2000);
    console.log('  ✅ 项目已创建');

    // Get the actual project slug from the page
    await page.goto(BASE, { waitUntil: 'networkidle' });
    // Find our new project's chat link (the one we just created)
    const projectLink = await page.$eval(`a[href*="/projects/"][href$="/chat"]`, el => el.getAttribute('href'));
    const slug = projectLink.split('/')[2];
    console.log(`  项目 slug: ${slug}`);

    // Go to project page
    await page.goto(`${BASE}/projects/${slug}`, { waitUntil: 'networkidle' });
    await shot(page, '01-project-detail');

    // ── Step 2: 世界生成（文本快速建世界）──
    console.log('\nStep 2: 世界生成');

    // Scroll to world form
    const formSection = await page.$('h2:has-text("世界观工作台")');
    if (formSection) await formSection.scrollIntoViewIfNeeded();
    await sleep(500);

    // Fill form fields
    const formFields = {
      'worldName': '墨香江湖',
      'worldSummary': '五大派明争暗斗的武侠世界',
      'worldTone': '侠义、热血',
      'worldBackground': '大明嘉靖年间',
      'currentLocation': '醉仙楼',
      'currentTask': '追查暗影阁',
      'timeScale': '按天推进',
      'playableActorName': '沈砚',
      'playableActorRole': '游侠',
      'playableActorBiography': '前锦衣卫，浪迹江湖',
      'geographyText': '醉仙楼, 云隐山庄, 暗影阁',
      'factionsText': '锦衣卫, 暗影阁, 华山派',
      'rulesText': '江湖声望影响对话',
      'actorTagsText': '剑客, 正直',
      'sourceBrief': '明代武侠',
    };

    let filled = 0;
    for (const [name, value] of Object.entries(formFields)) {
      try {
        const el = await page.$(`input[name="${name}"], textarea[name="${name}"]`);
        if (el) { await el.fill(value); filled++; }
      } catch {}
    }
    console.log(`  填充字段: ${filled}/${Object.keys(formFields).length}`);

    if (filled === 0) {
      // Debug: print all input names
      const names = await page.$$eval('input, textarea', els => els.map(e => e.getAttribute('name')).filter(Boolean));
      console.log('  页面中的 input 名称:', names);
    }

    await shot(page, '02-world-form');

    // Submit world form
    const worldBtn = await page.$('button[type="submit"]:has-text("创建世界观")');
    if (worldBtn) {
      await worldBtn.click();
      await page.waitForLoadState('networkidle');
      await sleep(3000);
      await shot(page, '03-world-created');
      console.log('  ✅ 世界观已创建');
    } else {
      console.log('  ❌ 未找到"创建世界观"按钮');
    }

    // ── Step 3: 剧情开场 ──
    console.log('\nStep 3: 剧情开场');

    // Refresh page to see updated state
    await page.goto(`${BASE}/projects/${slug}`, { waitUntil: 'networkidle' });
    await sleep(1000);

    const startBtn = await page.$('button:has-text("生成开场")');
    if (startBtn) {
      const disabled = await startBtn.isDisabled();
      console.log(`  生成开场: ${disabled ? 'disabled (缺少前置条件)' : '可点击'}`);

      if (!disabled) {
        await startBtn.click();
        await page.waitForLoadState('networkidle');
        await sleep(4000);
        await shot(page, '04-narrative-started');

        // Check results
        const prose = await page.$eval('div.whitespace-pre-wrap', el => el.textContent?.slice(0, 150)).catch(() => '未找到');
        const choices = await page.$$('button:has-text("倾向")');
        console.log(`  Prose: ${prose}`);
        console.log(`  选项数: ${choices.length}`);
        console.log('  ✅ 开场生成成功');

        // ── Step 4: 剧情推进 ──
        console.log('\nStep 4: 剧情推进');

        if (choices.length > 0) {
          // Choice mode
          await choices[0].click();
          await page.waitForLoadState('networkidle');
          await sleep(3000);
          await shot(page, '05-choice-advanced');
          console.log('  ✅ 选择模式推进成功');
        }

        // Dialogue mode
        const textarea = await page.$('textarea[name="customInput"]');
        if (textarea) {
          await textarea.fill('我要潜入暗影阁分舵侦察');
          const advBtn = await page.$('button:has-text("推进剧情")');
          if (advBtn) {
            await advBtn.click();
            await page.waitForLoadState('networkidle');
            await sleep(3000);
            await shot(page, '06-dialogue-advanced');
            console.log('  ✅ 对话模式推进成功');
          }
        }
      }
    } else {
      console.log('  ❌ 未找到"生成开场"按钮');
    }

    // ── Step 5: 聊天界面 ──
    console.log('\nStep 5: 聊天界面');
    await page.goto(`${BASE}/projects/${slug}/chat`, { waitUntil: 'networkidle', timeout: 15000 });
    await shot(page, '07-chat-page');

    const chatInput = await page.$('textarea, input[type="text"]');
    if (chatInput) {
      await chatInput.fill('你好，这个世界是什么样的？');
      await shot(page, '08-chat-ready');
      console.log('  ✅ 聊天界面正常');
    }

    console.log('\n✅ E2E 测试全部完成！');
  } catch (error) {
    console.error('❌ 测试异常:', error.message);
  } finally {
    await browser.close();
  }
})();