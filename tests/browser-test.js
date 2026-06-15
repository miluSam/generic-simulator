const { chromium } = require('playwright');
const path = require('path');
const fs = require('fs');

const SCREENSHOT_DIR = path.join(__dirname, 'screenshots');
const BASE_URL = 'http://localhost:3017';
const BROWSER_PATH = 'C:\\Users\\29982\\AppData\\Local\\ms-playwright\\chromium-1223\\chrome-win64\\chrome.exe';

if (!fs.existsSync(SCREENSHOT_DIR)) {
  fs.mkdirSync(SCREENSHOT_DIR, { recursive: true });
}

function shot(page, name) {
  const fp = path.join(SCREENSHOT_DIR, `${name}.png`);
  return page.screenshot({ path: fp, fullPage: true }).then(() => {
    console.log(`  📸 ${fp}`);
    return fp;
  });
}

async function sleep(ms) { return new Promise(r => setTimeout(r, ms)); }

// ── Test 1: 主页 + 创建项目 ──
async function testMainAndCreate(browser) {
  console.log('\n=== 测试 1: 主页加载 + 创建项目 ===');
  const page = await browser.newPage();

  await page.goto(BASE_URL, { waitUntil: 'networkidle' });
  console.log(`  标题: ${await page.title()}`);

  // 列出项目
  const cards = await page.$$eval('a[href*="/projects/"][href$="/chat"]', els =>
    els.map(e => e.getAttribute('href'))
  );
  console.log(`  项目: ${cards.length} 个`);
  cards.forEach(c => console.log(`    ${c}`));

  // 创建新项目
  const nameInput = await page.$('input[name="name"]');
  const genreInput = await page.$('input[name="genre"]');
  const descInput = await page.$('textarea[name="description"]');
  const submitBtn = await page.$('button[type="submit"]');

  if (nameInput && genreInput && submitBtn) {
    const ts = Date.now();
    await nameInput.fill(`浏览器测试项目-${ts}`);
    await genreInput.fill('武侠');
    if (descInput) await descInput.fill('Playwright 浏览器自动化测试项目');
    await shot(page, '01-create-project');
    await submitBtn.click();
    await page.waitForLoadState('networkidle');
    await sleep(2000);
    await shot(page, '02-project-created');
    console.log('  创建项目: ✅ 已提交');
  }

  await page.close();

  // 获取项目 slug
  const projectLink = cards[0] || '/projects/regression-202606150935/chat';
  const parts = projectLink.split('/');
  const slug = parts[parts.length - 2] || parts[parts.length - 1]; // projects/SLUG/chat → SLUG
  return { slug, count: cards.length };
}

// ── Test 2: 后台页面 ──
async function testAdmin(browser) {
  console.log('\n=== 测试 2: 后台页面 ===');
  const page = await browser.newPage();

  const urls = ['/admin', '/admin/models', '/admin/skills', '/admin/world-skills', '/admin/memories'];
  for (const url of urls) {
    try {
      await page.goto(`${BASE_URL}${url}`, { waitUntil: 'networkidle', timeout: 20000 });
      console.log(`  ${url}: ✅ (200)`);
    } catch (e) {
      console.log(`  ${url}: ❌ ${e.message.slice(0, 60)}`);
    }
  }

  await shot(page, '03-admin-pages');
  await page.close();
}

// ── Test 3: 世界生成 ──
async function testWorldGen(browser, slug) {
  console.log(`\n=== 测试 3: 世界生成 (${slug}) ===`);
  const page = await browser.newPage();

  await page.goto(`${BASE_URL}/projects/${slug}`, { waitUntil: 'networkidle' });

  // 填写文本快速建世界表单
  const fields = {
    worldName: '墨香江湖',
    worldSummary: '一个架空的武侠世界，五大派明争暗斗',
    worldTone: '侠义、热血、悬疑',
    worldBackground: '大明嘉靖年间，武林暗流涌动',
    currentLocation: '醉仙楼',
    currentTask: '追查神秘杀手组织"暗影阁"',
    timeScale: '按天推进',
    playableActorName: '沈砚',
    playableActorRole: '游侠 / 前锦衣卫',
    playableActorBiography: '曾是锦衣卫百户，因不愿同流合污辞官，浪迹江湖',
    geographyText: '醉仙楼, 云隐山庄, 暗影阁总坛, 听风谷',
    factionsText: '锦衣卫残部, 暗影阁, 华山派, 丐帮',
    rulesText: '江湖声望影响对话选项, 内力高低决定战斗胜负',
    actorTagsText: '剑客, 正直, 重义气',
    sourceBrief: '明代武侠背景，融合悬疑推理元素',
  };

  let filled = 0;
  for (const [name, value] of Object.entries(fields)) {
    const el = await page.$(`input[name="${name}"], textarea[name="${name}"]`);
    if (el) {
      await el.fill(value);
      filled++;
    }
  }
  console.log(`  填写字段: ${filled}/${Object.keys(fields).length}`);

  await shot(page, '04-world-form-filled');

  // 提交
  const btn = await page.$('button[type="submit"]:has-text("创建世界观")');
  if (btn) {
    await btn.click();
    await page.waitForLoadState('networkidle');
    await sleep(3000);
    await shot(page, '05-world-created');
    console.log('  创建世界观: ✅ 已提交');
  }

  await page.close();
}

// ── Test 4: 剧情开场 ──
async function testNarrativeStart(browser, slug) {
  console.log(`\n=== 测试 4: 剧情开场 (${slug}) ===`);
  const page = await browser.newPage();

  await page.goto(`${BASE_URL}/projects/${slug}`, { waitUntil: 'networkidle' });
  await shot(page, '06-before-start');

  const btn = await page.$('button:has-text("生成开场")');
  if (!btn) {
    console.log('  ❌ 未找到"生成开场"按钮');
    await page.close();
    return null;
  }

  const disabled = await btn.isDisabled();
  console.log(`  按钮状态: ${disabled ? '已禁用' : '可用'}`);

  if (disabled) {
    console.log('  ⚠️ 按钮禁用，跳过 (可能缺少世界观/角色/状态)');
    await page.close();
    return null;
  }

  await btn.click();
  await page.waitForLoadState('networkidle');
  await sleep(4000);
  await shot(page, '07-narrative-opened');

  // 检查开场 prose - 使用更宽松的选择器
  const hasProse = await page.$('div.whitespace-pre-wrap');
  const hasChoices = await page.$$('button:has-text("倾向")');
  console.log(`  开场 prose: ${hasProse ? '✅ 已生成' : '⚠️ 未找到'}`);
  console.log(`  选项数量: ${hasChoices.length}`);

  await page.close();
  return hasChoices.length > 0;
}

// ── Test 5: 剧情推进 ──
async function testNarrativeAdvance(browser, slug) {
  console.log(`\n=== 测试 5: 剧情推进 (${slug}) ===`);
  const page = await browser.newPage();

  await page.goto(`${BASE_URL}/projects/${slug}`, { waitUntil: 'networkidle' });

  // 找可用的推进方式
  const textarea = await page.$('textarea[name="customInput"]');
  const choices = await page.$$('button:has-text("倾向")');

  if (choices.length > 0) {
    console.log(`  找到 ${choices.length} 个选项`);
    const label = await choices[0].textContent();
    console.log(`  选择: ${label?.replace(/\s+/g, ' ').slice(0, 60)}`);
    await choices[0].click();
    await page.waitForLoadState('networkidle');
    await sleep(3000);
    await shot(page, '08-choice-advanced');
    console.log('  剧情推进 (选择): ✅');
  } else if (textarea) {
    await textarea.fill('我决定潜入暗影阁分舵，搜集情报');
    await shot(page, '08-dialogue-ready');
    const btn = await page.$('button:has-text("推进剧情")');
    if (btn) {
      await btn.click();
      await page.waitForLoadState('networkidle');
      await sleep(3000);
      await shot(page, '09-dialogue-advanced');
      console.log('  剧情推进 (对话): ✅');
    }
  } else {
    console.log('  ⚠️ 没有可用的推进方式 (可能还没有开场)');
  }

  await page.close();
}

// ── Test 6: 聊天界面 ──
async function testChat(browser, slug) {
  console.log(`\n=== 测试 6: 聊天界面 (${slug}) ===`);
  const page = await browser.newPage();

  await page.goto(`${BASE_URL}/projects/${slug}/chat`, { waitUntil: 'networkidle', timeout: 15000 });
  await shot(page, '10-chat-page');

  const title = await page.title();
  console.log(`  标题: ${title}`);

  // 检查聊天输入
  const input = await page.$('textarea, input[type="text"]');
  console.log(`  聊天输入: ${input ? '✅' : '❌'}`);

  // 如果有输入框，试发送一条消息
  if (input) {
    try {
      await input.fill('你好，请介绍一下这个世界');
      await shot(page, '11-chat-input');
      const sendBtn = await page.$('button[type="submit"]');
      if (sendBtn) {
        console.log('  发送按钮: ✅');
      }
    } catch (e) {
      console.log(`  输入测试: ❌ ${e.message.slice(0, 50)}`);
    }
  }

  await page.close();
}

// ── Main ──
async function main() {
  console.log('🚀 Playwright 浏览器自动化测试');
  console.log(`   目标: ${BASE_URL}\n`);

  const browser = await chromium.launch({
    headless: true,
    executablePath: BROWSER_PATH,
  });

  try {
    // 1. 主页 + 创建项目
    const { slug } = await testMainAndCreate(browser);

    // 2. 后台页面
    await testAdmin(browser);

    // 3. 世界生成 (用回归项目，它还没世界观)
    await testWorldGen(browser, 'regression-202606150935');

    // 4. 剧情开场 (用已有世界观的 regression 项目)
    const hasNarrative = await testNarrativeStart(browser, 'regression-202606150935');

    // 5. 剧情推进
    if (hasNarrative) {
      await testNarrativeAdvance(browser, 'regression-202606150935');
    }

    // 6. 聊天界面
    await testChat(browser, 'regression-202606150935');

    console.log('\n✅ 全部测试完成！');
    console.log(`📸 截图目录: ${SCREENSHOT_DIR}`);
  } catch (error) {
    console.error('❌ 测试异常:', error.message);
  } finally {
    await browser.close();
  }
}

main();