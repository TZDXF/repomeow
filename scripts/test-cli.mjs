/** Release console regression: --exe <built or installed repomeow-cli>. */
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { existsSync, mkdirSync, readFileSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { delimiter, dirname, join } from 'node:path';
import { getExe, parallel, run, strictUTF8, withTemp } from './cli-test-util.mjs';

const exe = getExe();
if (process.platform === 'win32') {
  const binary = readFileSync(exe);
  const pe = binary.readUInt32LE(0x3c);
  assert.equal(binary.readUInt16LE(pe + 24 + 68), 3, 'Expected console subsystem');
}
assert.throws(() => strictUTF8(Buffer.from([0xc3, 0x28])), TypeError);

const result = await withTemp('repomeow-console-', async root => {
  const data = join(root, 'data');
  const env = { ...process.env, REPOMEOW_DATA_DIR: data };
  let calls = 0;
  async function call(command, code = 0, selectedEnv = env, cwd, input) {
    const p = await run(exe, command, { env: selectedEnv, cwd }, input);
    assert.equal(p.code, code, JSON.stringify({ command, ...p }));
    const stdout = strictUTF8(p.stdout);
    const stderr = strictUTF8(p.stderr);
    calls += 1;
    if (code) {
      assert.equal(p.stdout.length, 0, stdout);
      const failure = JSON.parse(stderr);
      assert.deepEqual(Object.keys(failure).sort(), ['code', 'detail', 'message']);
      return failure;
    }
    assert.equal(p.stderr.length, 0, stderr);
    return ['--help', '--version'].includes(command[0]) ? stdout : JSON.parse(stdout);
  }

  await call(['--version']);
  await call(['--help']);
  assert(!existsSync(data), 'Help/version should not initialize business data');
  const home = join(root, 'home');
  const resourceData = join(root, 'resource-data');
  const library = join(resourceData, 'resource-library');
  const resourceEnv = { ...env, HOME: home, USERPROFILE: home, REPOMEOW_DATA_DIR: resourceData };
  const resource = (args, code = 0) => call(['resource', ...args], code, resourceEnv, root);
  assert.deepEqual(await resource(['skill', 'list']), []);
  assert.deepEqual(await resource(['mcp', 'list']), []);
  assert(!existsSync(resourceData));
  const skillDir = join(library, 'skills', 'demo');
  mkdirSync(join(skillDir, 'refs'), { recursive: true });
  const base = { createdAt: 1, updatedAt: 2 };
  const group = { ...base, id: 'g', name: '分组', sort: 1 };
  const skill = { ...base, id: 's', name: '演示', groupIds: ['g'], directory: 'demo' };
  writeFileSync(join(library, 'skills.json'), JSON.stringify({ groups: [group], skills: [skill] }));
  writeFileSync(join(skillDir, 'SKILL.md'), '正文');
  writeFileSync(join(skillDir, 'refs', '指南.md'), '附件');
  assert.equal((await resource(['skill', 'list']))[0].id, 's');
  assert.equal((await resource(['skill', 'groups']))[0].id, 'g');
  assert.deepEqual((await resource(['skill', 'get', '--id', 's'])).groupIds, ['g']);
  assert.equal((await resource(['skill', 'read', '--id', 's'])).content, '正文');
  assert.equal((await resource(['skill', 'read', '--id', 'missing'], 1)).code, 'resource_library_skill_not_found');
  const { files } = await resource(['skill', 'files', '--id', 's']);
  assert.deepEqual(files.find(f => f.path === 'refs/指南.md'), { path: 'refs/指南.md', bytes: 6 });
  const read = ['skill', 'read-file', '--id', 's', '--path'];
  assert.equal((await resource([...read, 'refs/指南.md'])).content, '附件');
  await resource([...read, '../../skills.json'], 1);
  const mcpServer = { ...base, id: 'm', name: 'demo', transport: 'stdio', enabled: true,
    command: 'secret-command', args: ['secret-arg'], env: { KEY: 'secret-key' },
    headers: { Authorization: 'secret-header' }, url: 'https://example.org/secret-url' };
  writeFileSync(join(library, 'mcp.json'), JSON.stringify([mcpServer]));
  const get = ['mcp', 'get', '--id', 'm'];
  const masked = await resource(get);
  assert(!JSON.stringify(masked).includes('secret'));
  assert.equal(masked.env.KEY, '***');
  assert.deepEqual(await resource(['mcp', 'list']), [masked]);
  assert.equal((await resource([...get, '--show-secrets'])).headers.Authorization, 'secret-header');
  assert.equal((await resource(['mcp', 'get', '--id', 'missing'], 1)).code, 'resource_library_mcp_not_found');
  const snapshot = await resource(['project', '-d', '.']);
  assert.equal(snapshot.skills.resources[0].id, 's');
  assert.equal(snapshot.mcp.resources[0].id, 'm');
  assert(!JSON.stringify(snapshot).includes('secret'));
  mkdirSync(join(home, '.codex', 'skills', 'demo'), { recursive: true });
  writeFileSync(join(home, '.codex', 'skills', 'demo', 'SKILL.md'), 'demo');
  const global = await resource(['global', '--kind', 'skills']);
  assert.deepEqual(Object.keys(global), ['skills']);
  assert(global.skills.deployments.some(d => d.path === '.codex/skills/demo'));
  assert(!existsSync(join(resourceData, 'global-ai-resources.json')));
  assert(!existsSync(join(library, 'library.json')));
  assert(!existsSync(join(resourceData, 'project-ai')));
  symlinkSync(home, join(skillDir, 'outside'), process.platform === 'win32' ? 'junction' : 'dir');
  await resource([...read, 'outside/.codex/skills/demo/SKILL.md'], 1);
  await resource(['skill', 'files', '--id', 's'], 1);
  writeFileSync(join(library, 'skills.json'), '{');
  await resource(['skill', 'list'], 1);
  assert.equal((await call(['project', 'add'], 2)).code, 'invalid_arguments');
  assert(!existsSync(data), 'Parse failures should not publish invalidation');
  assert.equal((await call(['unknown-command'], 2)).code, 'invalid_arguments');
  assert.equal((await call(['project', 'get', '-p', join(root, 'missing')], 1)).code, 'project_not_found');
  const relativeEnv = { ...env, REPOMEOW_DATA_DIR: join(root, 'relative-data') };
  const a = join(root, 'first');
  const b = join(root, 'second');
  mkdirSync(a);
  mkdirSync(b);
  assert.equal((await call(['project', 'add', '-p', '   ', '--name', 'empty'], 2, relativeEnv, a)).code, 'invalid_arguments');
  // Read-only commands share no CLI writer lock: race first open on a brand-new database.
  const emptyLists = await parallel(Array.from({ length: 4 }, () =>
    call(['project', 'list'], 0, relativeEnv)));
  assert(emptyLists.every(list => list.projects.length === 0));
  const first = await call(['project', 'add', '-p', '.', '--name', 'one'], 0, relativeEnv, a);
  assert.equal(first.path, a);
  assert.equal((await call(['project', 'get', '-p', '.'], 1, relativeEnv, b)).code, 'project_not_found');
  const second = await call(['project', 'add', '-p', '.', '--name', 'two'], 0, relativeEnv, b);
  assert.notEqual(first.id, second.id);
  assert.equal((await call(['project', 'get', '-p', a], 0, relativeEnv, b)).id, first.id);
  assert.equal((await call(['project', 'get', '-p', '.'], 0, relativeEnv, b)).id, second.id);
  const daily = await call(['report', 'history-create', '-p', a, '-p', b, '--period-type', 'daily',
    '--date-from', '2026-03-02', '--date-to', '2026-03-02', '--content', '跨项目日报'], 0, relativeEnv);
  assert.equal(daily.rangeLabel, '2026-03-02');
  const detail = await call(['report', 'history-get', '--id', daily.historyId], 0, relativeEnv);
  assert.deepEqual(detail.projectIds, [first.id, second.id]);
  assert.equal(detail.periodType, 'daily');
  assert.equal(detail.result, '跨项目日报');
  const project = join(root, '中文项目');
  mkdirSync(project);
  const added = await call(['project', 'add', '-p', project, '--name', '中文项目', '--description', '初始']);
  assert(JSON.stringify(added).includes('中文项目'));
  await call(['project', 'update', '-p', project, '--name', '更新名称', '--description', '更新']);
  assert(JSON.stringify(await call(['project', 'list'])).includes('更新名称'));
  const create = ['report', 'history-create', '-p', project, '--period-type', 'weekly'];
  await call(create, 2);
  await call([...create, '--content', 'a', '--stdin'], 2);
  await call([...create, '--content', 'a', '--date-from', '2026-02-30'], 2);
  await call([...create, '--content', 'a', '--date-from', '2026-03-02', '--date-to', '2026-03-01'], 2);
  const content = '# 周报\n\n- 完成测试  \n  详情\n';
  const { historyId } = await call([...create, '--stdin'], 0, env, root, content);
  const getReport = ['report', 'history-get', '--id', historyId];
  const updateReport = ['report', 'history-update', '--id', historyId];
  const reportSnapshot = await call(getReport);
  assert.equal(reportSnapshot.result, content);
  assert.deepEqual(reportSnapshot.projectIds, [added.id]);
  assert.equal(reportSnapshot.periodType, 'weekly');
  assert.deepEqual(reportSnapshot.commits, []);
  assert.equal((await call([...updateReport, '--content', '   '], 2)).code, 'invalid_arguments');
  assert.equal((await call([...create, '--stdin'], 2, env, root, ' \n\t ')).code, 'invalid_arguments');
  assert.equal((await call([...create, '--stdin'], 2, env, root, '\ufeff')).code, 'invalid_arguments');
  assert.deepEqual(await call(getReport), reportSnapshot);
  const markdown = join(root, '周报.md');
  writeFileSync(markdown, '\ufeff# 更新\r\n');
  await call([...updateReport, '--file', markdown]);
  assert.deepEqual(await call(getReport), { ...reportSnapshot, result: '# 更新\r\n' });
  await call([...updateReport, '--content', '再次更新']);
  assert.deepEqual(await call(getReport), { ...reportSnapshot, result: '再次更新' });
  await call(['report', 'history-delete', '--id', historyId]);
  assert.equal((await call([...updateReport, '--content', '已删除'], 1)).code, 'report_not_found');

  const tag = await call(['tag', 'create', '--name', '中文标签']);
  await call(['tag', 'update', '--id', tag.id, '--name', '中文标签', '--color', '#ff0000']);
  await call(['tag', 'set-project', '-p', project, '--tag-ids', tag.id]);
  for (const type of ['git', 'wiki']) {
    for (const enabled of [true, false]) {
      await call(['project', 'set-notify-' + type + '-update', '-p', project, '--enabled', String(enabled)]);
      const current = await call(['project', 'get', '-p', project]);
      assert.equal(current['notify_' + type + '_update'], enabled);
    }
  }
  assert.equal((await call(['notify', 'kinds'])).kinds.length, 12);
  assert.deepEqual((await call(['notify', 'events'])).events, ['git_update', 'wiki_update', 'app_update', 'report']);
  const bot = await call(['notify', 'add', '--kind', 'telegram', '--events', 'report', '--option', 'chatId=123', '--stdin'],
    0, env, root, JSON.stringify({ secret: 'private-token' }));
  assert.equal(bot.secretSet, true);
  assert.deepEqual(await call(['notify', 'update', '--id', bot.id, '--enabled', 'true']), bot);
  const badInput = await call(['notify', 'update', '--id', bot.id, '--stdin'], 2, env, root, '{"secret":"private-token","unexpected":true}');
  assert(!JSON.stringify(badInput).includes('private-token'));
  for (const input of [
    '{"secret":',
    JSON.stringify({ secret: '   ' }),
    JSON.stringify({ webhookUrl: '' }),
    '{}',
    'x'.repeat(64 * 1024 + 1),
  ]) {
    assert.equal((await call(['notify', 'update', '--id', bot.id, '--stdin'], 2, env, root, input)).code, 'invalid_arguments');
  }
  assert.equal((await call(['notify', 'update', '--id', bot.id, '--clear-secret'], 1)).code, 'notify_channel_invalid');
  const receiver = createServer((req, res) => {
    req.resume();
    res.end('ok');
  });
  receiver.listen(0, '127.0.0.1');
  await once(receiver, 'listening');
  try {
    const webhookUrl = 'http://127.0.0.1:' + receiver.address().port + '/private-path';
    const created = await call(['notify', 'add', '--kind', 'generic', '--events', 'git_update,report', '--stdin'],
      0, env, root, JSON.stringify({ webhookUrl }));
    const target = ['--id', created.id];
    assert.equal(created.webhookUrlSet, true);
    assert.equal((await call(['notify', 'update', ...target, '--name', '测试'])).name, '测试');
    assert.equal((await call(['notify', 'set-enabled', ...target, '--enabled', 'false'])).enabled, false);
    await call(['notify', 'set-events', ...target, '--events', 'wiki_update,wiki_update']);
    assert.equal((await call(['notify', 'set-events', ...target, '--events', 'report,bad'], 1)).code, 'notify_channel_invalid');
    assert.deepEqual((await call(['notify', 'get', ...target])).events, ['wiki_update']);
    const channels = (await call(['notify', 'list'])).channels;
    assert.equal(channels.length, 2);
    assert(!JSON.stringify(channels).includes('private-'));
    assert.equal((await call(['notify', 'test', ...target])).ok, true);
    const { logs } = await call(['notify', 'log', '--limit', '1']);
    assert.equal(logs[0].channelId, created.id);
    assert.equal(logs[0].event, 'test');
    await call(['notify', 'delete', ...target]);
    assert.equal((await call(['notify', 'get', ...target], 1)).code, 'notify_channel_not_found');
    assert.deepEqual((await call(['notify', 'list'])).channels, [bot]);
    await call(['notify', 'delete', '--id', bot.id]);
  } finally {
    receiver.close();
  }

  const hookStages = await call(['hook', 'stages']);
  assert.equal(hookStages.stages.length, 10);
  assert.equal(hookStages.kinds.length, 6);
  assert.equal(hookStages.stages.find(s => s.name === 'before_pull').blocking, true);
  assert.deepEqual(await call(['hook', 'runs', '--project-id', added.id, '--limit', '5']), { runs: [] });
  assert.equal((await call(['hook', 'list'], 2)).code, 'invalid_arguments');
  assert.equal((await call(['hook', 'list', '-p', project, '--project-id', added.id], 2)).code, 'invalid_arguments');
  assert.equal((await call(['hook', 'list', '--project-id', 999999], 1)).code, 'project_not_found');
  assert.equal((await call(['hook', 'save', '--project-id', added.id, '--kind', 'inlineCommand', '--target-key', 'echo hi'], 2)).code, 'invalid_arguments');
  assert.equal((await call(['hook', 'runs', '--project-id', added.id, '--limit', '0'], 2)).code, 'invalid_arguments');
  const script = await call(['script', 'create', '-p', project, '--name', 'custom', '--command', 'echo first']);
  await call(['script', 'update', '--id', script.id, '--name', 'custom', '--command', 'echo updated']);
  await call(['pin', 'set', '-p', project, '--kind', 'customCommand', '--target-key', script.id,
    '--pinned', 'true', '--label', 'custom', '--command', 'echo updated']);
  const cards = async () => (await call(['pin', 'list', '-p', project])).pins;
  const [{ id: cardId }] = await cards();
  await call(['pin', 'update', '-p', project, '--id', cardId, '--name', '启动', '--icon', 'rocket']);
  await call(['pin', 'update', '-p', project, '--id', cardId, '--description', '启动本地服务']);
  await call(['pin', 'set', '-p', project, '--kind', 'packageScript', '--target-key', '.\nbuild',
    '--pinned', 'true', '--label', 'build', '--command', 'pnpm build']);
  const buildId = (await cards())[1].id;
  await call(['pin', 'reorder', '-p', project, '--ids', `${buildId},${cardId}`]);
  await call(['pin', 'reorder', '-p', project, '--ids', `${cardId},${cardId}`], 1);
  const reordered = await cards();
  assert.deepEqual(reordered.map(p => p.id), [buildId, cardId]);
  assert.equal(reordered[1].card_name, '启动');
  assert.equal(reordered[1].card_icon, 'rocket');
  assert.equal(reordered[1].card_description, '启动本地服务');
  assert.equal(reordered[1].command, 'echo updated');
  await call(['pin', 'reset', '-p', project, '--id', cardId]);
  assert.equal((await cards())[1].card_name, null);
  await call(['hidden', 'set', '-p', project, '--kind', 'packageFile', '--target-key', 'package.json', '--hidden', 'true']);
  await call(['hidden', 'set', '-p', project, '--kind', 'packageFile', '--target-key', 'package.json', '--hidden', 'false']);
  await call(['script', 'delete', '--id', script.id]);
  const beforeFailure = statSync(join(data, 'projects.db')).size;
  await call(['tag', 'create', '--name', '中文标签'], 1);
  assert(statSync(join(data, 'projects.db')).size >= beforeFailure);
  await call(['project', 'archive', '-p', project]);
  assert.equal((await call(['project', 'list'])).projects.length, 0);
  await call(['project', 'unarchive', '-p', project]);
  await call(['file', 'save', '-p', project, '--path', 'test.txt', '--content', '中文 UTF-8']);
  assert.deepEqual(readFileSync(join(project, 'test.txt')), Buffer.from('中文 UTF-8'));
  await call(['file', 'save', '-p', project, '--path', '../escape.txt', '--content', 'bad'], 1);
  assert(!existsSync(join(root, 'escape.txt')));
  const config = await call(['ai', 'config-get']);
  const validConfig = join(data, 'ai-config.json');
  const initial = readFileSync(validConfig);
  const invalid = join(root, 'invalid.json');
  writeFileSync(invalid, '{');
  await call(['ai', 'config-save', '--file', invalid], 1);
  assert.deepEqual(readFileSync(validConfig), initial);
  const valid = join(root, 'config.json');
  writeFileSync(valid, JSON.stringify(config));
  await call(['ai', 'config-save', '--file', valid]);
  const schedules = join(root, 'schedules.json');
  writeFileSync(schedules, '[]');
  await call(['report', 'schedules-save', '--file', schedules]);
  await call(['report', 'system-schedule-save', '--enabled', 'false', '--interval-minutes', '3']);
  await call(['ai', 'usage-clear']);
  const server = createServer((_request, response) => {
    response.writeHead(200, { 'Content-Type': 'application/json' });
    response.end('{"username":"local-fixture"}');
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  try {
    const account = await call(['account', 'add', '--provider', 'gitlab', '--label', 'fixture',
      '--base-url', `http://127.0.0.1:${server.address().port}`, '--token', 'test-only-token']);
    await call(['account', 'update', '--id', account.id, '--label', 'updated']);
    await call(['account', 'remove', '--id', account.id]);
    const stdinAcc = await call(['account', 'add', '--provider', 'gitlab', '--label', 'stdin-acc',
      '--base-url', `http://127.0.0.1:${server.address().port}`, '--token-stdin'],
      0, env, root, 'stdin-secret-token-xyz\n');
    assert.equal(stdinAcc.id > 0, true);
    assert(!JSON.stringify(await call(['account', 'list'])).includes('stdin-secret-token-xyz'));
    await call(['account', 'update', '--id', stdinAcc.id, '--label', 'stdin-acc-2']);
    await call(['account', 'remove', '--id', stdinAcc.id]);
    assert.equal((await call(['account', 'list'])).accounts.length, 0);
  } finally {
    await new Promise((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
  }
  await call(['wiki', 'config-set', '-p', project, '--concurrency', '3']);
  await call(['wiki', 'delete', '-p', project]);

  // Independent console processes contend on the same data root.
  await parallel(Array.from({ length: 8 }, (_, n) => call(['tag', 'create', '--name', `parallel-${n}`])));
  assert.equal((await call(['tag', 'list'])).tags.length, 9);
  const commit = join(root, 'commit.md');
  const report = join(root, 'report.md');
  writeFileSync(commit, '提交提示词');
  writeFileSync(report, '报告提示词');
  await parallel([
    call(['prompt', 'set', '--commit-file', commit]),
    call(['prompt', 'set', '--report-file', report]),
  ]);
  const prompts = await call(['prompt', 'get']);
  assert.equal(prompts.commit, '提交提示词');
  assert.equal(prompts.report, '报告提示词');
  await parallel(Array.from({ length: 4 }, (_, n) => call(['file', 'save', '-p', project,
    '--path', 'test.txt', '--content', String(n).repeat(10_000)])));
  assert(Array.from({ length: 4 }, (_, n) => String(n).repeat(10_000))
    .includes(strictUTF8(readFileSync(join(project, 'test.txt')))));
  // ── Wave 1 新增/变更命令端到端契约(全部在临时目录与本地数据根内) ──
  const extraReportIds = [];
  for (const day of ['03', '04', '05']) {
    const created = await call(['report', 'history-create', '-p', project, '--period-type', 'daily',
      '--date-from', `2026-03-${day}`, '--date-to', `2026-03-${day}`, '--content', `daily-${day}`]);
    extraReportIds.push(created.historyId);
  }
  const page2 = await call(['report', 'history-list', '--project-id', String(added.id),
    '--period-type', 'daily', '--date-from', '2026-03-03', '--date-to', '2026-03-05', '--limit', '1', '--offset', '1']);
  assert.equal(page2.total, 3);
  assert.equal(page2.limit, 1);
  assert.equal(page2.offset, 1);
  assert.equal(page2.reports.length, 1);
  assert(!('result' in page2.reports[0]), 'history-list items must be summaries without result body');
  await call(['report', 'history-list', '--project-id', String(added.id), '-p', project], 2);
  const projectPage = await call(['project', 'reports', '-p', project, '--limit', '2', '--offset', '1']);
  assert.equal(projectPage.reports.length, 2);
  const firstExtraId = extraReportIds[0];
  const updHist = await call(['report', 'history-update', '--id', String(firstExtraId), '--content', 'updated-body-1']);
  assert.equal(updHist.updated, true);
  assert.equal(typeof updHist.desktopNotified, 'boolean');
  const exportFile = join(root, 'export-one.md');
  const exported = await call(['report', 'history-export', '--id', String(firstExtraId), '--file', exportFile]);
  assert.equal(exported.exported, true);
  assert(readFileSync(exportFile, 'utf8').includes('updated-body-1'));
  assert.equal((await call(['report', 'history-export', '--id', String(firstExtraId), '--file', exportFile], 1)).code, 'file_exists');
  assert.equal((await call(['report', 'history-export', '--id', String(firstExtraId), '--file', exportFile, '--overwrite'])).exported, true);

  const makeSchedule = (id, time) => ({
    id, name: id.toUpperCase(), enabled: false, reportType: 'daily', projectIds: [added.id],
    tagIds: [], workspaceIds: [], authorMode: 'me', authors: [], splitByAuthor: false,
    timeOfDay: time, weekdaysOnly: false, chineseWorkdayOnly: false, previousDay: true,
    weeklyWorkweek: true, weeklyStartWeekday: 1, weeklyEndWeekday: 5,
  });
  const twoSchedules = join(root, 'two-schedules.json');
  writeFileSync(twoSchedules, JSON.stringify([makeSchedule('s1', '09:00'), makeSchedule('s2', '11:00')]));
  await call(['report', 'schedules-save', '--file', twoSchedules]);
  const listedSchedules = (await call(['report', 'schedules'])).schedules;
  const s1Full = { ...listedSchedules.find(x => x.id === 's1'), timeOfDay: '10:30' };
  assert.equal((await call(['report', 'schedule-set', '--content', JSON.stringify(s1Full)])).timeOfDay, '10:30');
  const afterSet = (await call(['report', 'schedules'])).schedules;
  assert.equal(afterSet.length, 2);
  assert.equal(afterSet.find(x => x.id === 's2').timeOfDay, '11:00');
  assert.equal((await call(['report', 'schedule-delete', '--id', 's2'])).deleted, true);
  assert.deepEqual((await call(['report', 'schedules'])).schedules.map(x => x.id), ['s1']);
  assert.equal((await call(['report', 'schedule-delete', '--id', 's2'], 1)).code, 'schedule_not_found');
  assert.equal((await call(['report', 'schedule-run', '--id', 'no-such-schedule'], 1)).code, 'schedule_not_found');
  assert.equal((await call(['report', 'generate', '-p', project, '--period-type', 'daily', '--preview-max-bytes', '0'], 2)).code, 'invalid_arguments');

  assert.equal((await call(['file', 'save', '-p', project, '--path', 'stdin-save.txt', '--stdin'], 0, env, root, 'from-stdin')).saved, true);
  assert.equal(readFileSync(join(project, 'stdin-save.txt'), 'utf8'), 'from-stdin');
  await call(['file', 'save', '-p', project, '--path', 'stdin-save.txt', '--content', 'from-expected', '--expected-content', 'from-stdin']);
  assert.equal((await call(['file', 'save', '-p', project, '--path', 'stdin-save.txt', '--content', 'should-not-write', '--expected-content', 'mismatch'], 1)).code, 'save_source_changed');
  assert.equal(readFileSync(join(project, 'stdin-save.txt'), 'utf8'), 'from-expected');
  await call(['file', 'save', '-p', project, '--path', 'stdin-save.txt', '--content', 'a', '--stdin'], 2);

  const h1 = await call(['hook', 'save', '-p', project, '--stage', 'before_push', '--kind', 'inlineCommand', '--target-key', 'echo hook-ok-1', '--label', 'h1']);
  const h2 = await call(['hook', 'save', '-p', project, '--stage', 'before_push', '--kind', 'inlineCommand', '--target-key', 'echo hook-ok-2', '--label', 'h2']);
  const h1Upd = await call(['hook', 'update', '--id', String(h1.id), '--label', 'renamed-h1']);
  assert.equal(h1Upd.label, 'renamed-h1');
  assert.equal(h1Upd.target_key, h1.target_key);
  assert.equal(h1Upd.enabled, true);
  await call(['hook', 'update', '--id', String(h1.id)], 2);
  await call(['hook', 'reorder', '-p', project, '--stage', 'before_push', '--ids', String(h1.id)], 2);
  assert.equal((await call(['hook', 'reorder', '-p', project, '--stage', 'before_push', '--ids', `${h2.id},${h1.id}`])).reordered, true);
  const headlessRun = await call(['hook', 'run', '--headless', '-p', project, '--stage', 'before_push']);
  assert.equal(headlessRun.headless, true);
  assert.equal(headlessRun.failed, 0);
  assert.equal(headlessRun.runs.length, 2);
  assert(headlessRun.runs.every(r => r.session_id === null));
  await call(['hook', 'run', '--headless', '--no-wait', '-p', project, '--stage', 'before_push'], 2);
  assert.equal((await call(['hook', 'clear-runs', '-p', project, '--stage', 'before_push'])).deleted, 2);

  const assetsProj = join(root, 'assets-proj');
  mkdirSync(assetsProj);
  writeFileSync(join(assetsProj, 'package.json'), JSON.stringify({ name: 'demo-pkg', scripts: { dev: 'vite' } }));
  const assets = await call(['project', 'assets', '-p', assetsProj, '--kind', 'npm']);
  assert.deepEqual(assets.kinds, ['npm']);
  assert.equal(assets.npm[0].package_name, 'demo-pkg');
  await call(['project', 'assets', '-p', assetsProj, '--kind', 'bad-kind'], 2);

  const onebot = await call(['notify', 'add', '--kind', 'qq', '--events', 'report',
    '--option', 'provider=OneBot', '--option', 'targetType=Group', '--option', 'targetId=12345',
    '--webhook-url', 'http://127.0.0.1:1/onebot-secret-path']);
  assert.equal(onebot.options.provider, 'onebot');
  assert.equal(onebot.options.targetType, 'group');
  assert(!JSON.stringify(await call(['notify', 'get', '--id', onebot.id])).includes('onebot-secret-path'));
  assert.equal((await call(['notify', 'update', '--id', onebot.id, '--option', 'provider=serverchan'], 1)).code, 'notify_channel_invalid');
  const gotify = await call(['notify', 'add', '--kind', 'gotify', '--events', 'report',
    '--option', 'server=http://127.0.0.1:18081/gotify/', '--stdin'], 0, env, root, JSON.stringify({ secret: 'gotify-secret-key-123' }));
  const notifyGet = await call(['notify', 'get', '--id', gotify.id]);
  assert.equal(notifyGet.options.server, 'http://127.0.0.1:18081/gotify');
  assert(!JSON.stringify(await call(['notify', 'list'])).includes('gotify-secret-key-123'));
  await call(['notify', 'delete', '--id', onebot.id]);
  await call(['notify', 'delete', '--id', gotify.id]);

  const aiCfgHash = await call(['ai', 'config-get']);
  assert(typeof aiCfgHash.configHash === 'string' && aiCfgHash.configHash.length > 0);
  const providerSetRes = await call(['ai', 'provider-set', '--content', JSON.stringify({
    id: 'tmp-e2e-provider', name: 'TmpE2E', baseUrl: 'http://127.0.0.1:1/v1', apiKey: 'local-test-key',
    api: 'openai-completions', models: [{ id: 'm1', name: 'M1', contextWindow: 8192, maxTokens: 1024 }],
  })]);
  assert.equal(providerSetRes.saved, true);
  assert.equal((await call(['ai', 'provider-delete', '--id', 'tmp-e2e-provider'])).deleted, true);
  assert.equal((await call(['ai', 'provider-delete', '--id', 'tmp-e2e-provider'], 1)).code, 'ai_provider_not_found');
  const aiCfgFile = join(root, 'ai-cas.json');
  writeFileSync(aiCfgFile, JSON.stringify(aiCfgHash));
  assert.equal((await call(['ai', 'config-save', '--file', aiCfgFile, '--expected-hash', 'sha256:0000'], 1)).code, 'ai_config_conflict');

  // 资源库写闭环使用全新的独立数据根,避开前面故意写坏的 skills.json fixture
  const rwData = join(root, 'rw-resource-data');
  const rwHome = join(root, 'rw-home');
  const rwProj = join(root, 'rw-project');
  mkdirSync(rwHome, { recursive: true });
  mkdirSync(rwProj, { recursive: true });
  const rwEnv = { ...env, HOME: rwHome, USERPROFILE: rwHome, REPOMEOW_DATA_DIR: rwData };
  const rwCall = (args, code = 0, input) => call(args, code, rwEnv, rwProj, input);
  assert((await rwCall(['cli', 'install-skill'])).installed.includes('repomeow'));
  assert((await rwCall(['cli', 'install-skill'])).updated.includes('repomeow'));
  const pathStatus = await rwCall(['cli', 'path-status']);
  assert.equal(typeof pathStatus.inPath, 'boolean');
  assert(pathStatus.directory.length > 0);
  const mcpInputFile = join(root, 'mcp-in.json');
  writeFileSync(mcpInputFile, JSON.stringify({ name: 'e2e-mcp', transport: 'stdio', command: 'secret-cmd', args: ['secret-arg'], env: { MCP_SECRET: 'secret-env' } }));
  const mcpCreated = await rwCall(['resource', 'mcp', 'create', '--file', mcpInputFile]);
  const mcpMasked = (await rwCall(['resource', 'mcp', 'list'])).find(x => x.id === mcpCreated.id);
  assert.equal(mcpMasked.command, '***');
  assert(mcpMasked.args.every(a => a === '***'));
  assert.equal(mcpMasked.env.MCP_SECRET, '***');
  writeFileSync(mcpInputFile, JSON.stringify({ name: 'e2e-mcp-renamed', transport: 'stdio', command: 'new-cmd', args: ['--flag'] }));
  assert.equal((await rwCall(['resource', 'mcp', 'update', '--id', mcpCreated.id, '--file', mcpInputFile])).name, 'e2e-mcp-renamed');
  assert.deepEqual(await rwCall(['resource', 'mcp', 'delete', '--id', mcpCreated.id]), { deleted: mcpCreated.id });
  const libSkills = await rwCall(['resource', 'skill', 'list']);
  const builtinSkillId = libSkills.find(x => x.name === 'repomeow').id;
  const rwProjSnapshot = await rwCall(['resource', 'project', '-d', rwProj, '--kind', 'skills']);
  const rev1 = rwProjSnapshot.skills.revision;
  assert.equal((await rwCall(['resource', 'project', 'add', '-d', rwProj, '--kind', 'skills', '--ids', builtinSkillId, '--revision', rev1])).applied, 1);
  assert.equal((await rwCall(['resource', 'project', 'add', '-d', rwProj, '--kind', 'skills', '--ids', builtinSkillId, '--revision', rev1], 1)).code, 'project_ai_conflict');

  assert.deepEqual(await call(['settings', 'get', '--keys', 'language,aiConcurrency']),
    { language: 'zh-CN', aiConcurrency: 2 });
  const setRes = await call(['settings', 'set', '--patch', '{"language":"en-US","aiConcurrency":3}']);
  assert.equal(setRes.language, 'en-US');
  assert.equal(setRes.aiConcurrency, 3);
  await call(['settings', 'set', '--patch', '{"theme":"dark","notAllowedKey":1}'], 2);
  assert.deepEqual(await call(['settings', 'get', '--keys', 'theme,language,aiConcurrency']),
    { theme: 'system', language: 'en-US', aiConcurrency: 3 });
  assert(Array.isArray((await call(['toolchain', 'list'])).tools));
  assert(Array.isArray((await call(['jdk', 'list'])).items));

  const chatProj = join(root, 'chat-proj');
  mkdirSync(chatProj);
  assert.deepEqual(await call(['chat', 'session-list', '-p', chatProj]), { projectPath: chatProj, sessions: [] });
  assert.equal((await call(['chat', 'session-get', '--session-id', '../../etc', '-p', chatProj], 2)).code, 'invalid_arguments');
  assert.equal((await call(['chat', 'send', '-p', chatProj, '--message', 'hi', '--content', 'also'], 2)).code, 'invalid_arguments');
  assert.equal((await call(['chat', 'session-get', '--session-id', 'missing-session', '-p', chatProj], 1)).code, 'chat_session_not_found');

  const otherEnv = { ...env, REPOMEOW_DATA_DIR: join(root, 'other') };
  assert.equal((await call(['project', 'list'], 0, otherEnv)).projects.length, 0);
  assert((await call(['project', 'list'])).projects.length > 0);
  if (process.platform === 'win32') {
    // Windows environment names are case insensitive; avoid duplicate Path/PATH.
    const pathKey = Object.keys(env).find(key => key.toLowerCase() === 'path') ?? 'PATH';
    const shellEnv = { ...env, [pathKey]: dirname(exe) + delimiter + (env[pathKey] ?? '') };
    for (const [command, code] of [['project list', 0], ['project add', 2], ['project get -p missing-project', 1]]) {
      const p = await run(process.env.ComSpec ?? 'cmd.exe',
        ['/d', '/s', '/c', `repomeow-cli ${command} >out.json 2>err.json`], { env: shellEnv, cwd: root });
      assert.equal(p.code, code);
      const out = strictUTF8(readFileSync(join(root, 'out.json')));
      const err = strictUTF8(readFileSync(join(root, 'err.json')));
      if (code) {
        assert.equal(out, '');
        assert(JSON.parse(err).code);
      } else {
        assert.equal(err, '');
        assert.equal(JSON.parse(out).projects[0].name, '更新名称');
      }
      calls += 1;
    }
  }
  const revisions = JSON.parse(strictUTF8(readFileSync(join(data, 'cli-revisions.json'))));
  assert(['project', 'tag', 'file', 'wiki', 'ai', 'prompt', 'report', 'notify'].every(domain => domain in revisions));
  await call(['tag', 'delete', '--id', tag.id]);
  await call(['project', 'delete', '-p', project]);
  assert.equal((await call(['project', 'list'])).projects.length, 0);
  assert.equal(calls, process.platform === 'win32' ? 227 : 224);
  return { passed: true, calls, exe, tag };
});
console.log(JSON.stringify(result));
