#!/usr/bin/env node
// Merge Codex CLI rollout session logs for one project into a single readable Markdown digest.
// Usage: node tools/merge-codex-sessions.mjs <cwd-of-project> <out.md> [dateDir ...]
// dateDir defaults to today's folders found under ~/.codex/sessions.
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const targetCwd = process.argv[2];
const outFile = process.argv[3];
if (!targetCwd || !outFile) {
  console.error('usage: merge-codex-sessions.mjs <project-cwd> <out.md> [dateDir ...]');
  process.exit(2);
}
const sessionsRoot = path.join(os.homedir(), '.codex', 'sessions');

// Collect candidate rollout files
let dateDirs = process.argv.slice(4);
if (dateDirs.length === 0) {
  // all yyyy/mm/dd dirs
  for (const y of fs.readdirSync(sessionsRoot)) {
    const yp = path.join(sessionsRoot, y);
    if (!fs.statSync(yp).isDirectory()) continue;
    for (const m of fs.readdirSync(yp)) {
      const mp = path.join(yp, m);
      if (!fs.statSync(mp).isDirectory()) continue;
      for (const d of fs.readdirSync(mp)) dateDirs.push(`${y}/${m}/${d}`);
    }
  }
}

const files = [];
for (const dd of dateDirs) {
  const dir = path.join(sessionsRoot, dd);
  if (!fs.existsSync(dir)) continue;
  for (const f of fs.readdirSync(dir)) {
    if (!f.endsWith('.jsonl')) continue;
    const fp = path.join(dir, f);
    let first = '';
    const fd = fs.openSync(fp, 'r');
    const buf = Buffer.alloc(65536);
    const n = fs.readSync(fd, buf, 0, buf.length, 0);
    fs.closeSync(fd);
    first = buf.toString('utf8', 0, n).split('\n', 1)[0];
    try {
      const meta = JSON.parse(first);
      if (meta.type === 'session_meta' && meta.payload && meta.payload.cwd === targetCwd) {
        files.push({ fp, f, dd, thread: meta.payload.id, started: meta.payload.timestamp });
      }
    } catch { /* not a rollout */ }
  }
}
files.sort((a, b) => (a.started < b.started ? -1 : 1));
console.error(`matched ${files.length} rollout files for ${targetCwd}`);

// Extract user/assistant messages, dedup across resumed rollouts
const SKIP_PREFIXES = [
  '<environment_context>', '<user_instructions>', '<turn_aborted', '<permissions',
  '# AGENTS.md', '<system', '<compact', '<summary>', '<user-prompt-submit-hook',
  '<skill>', '<skills>', '<command-name>', '<local-command', '<available_skills>',
];
// Messages that are mostly injected skill/context blocks but contain a real request
// under a "## My request:" marker are unwrapped instead of dropped.
function unwrapRequest(text) {
  const marker = '## My request:';
  const idx = text.indexOf(marker);
  if (idx >= 0 && text.includes('# Files mentioned by the user')) {
    const filesPart = text.slice(0, idx);
    const files = [...filesPart.matchAll(/^## (.+?): (.+)$/gm)].map(m => `- \`${m[2].trim()}\``).join('\n');
    const req = text.slice(idx + marker.length).trim();
    return (files ? `*[附带文件]*\n${files}\n\n` : '') + req;
  }
  return text;
}
const seen = new Set();
const items = [];
let stats = { lines: 0, kept: 0, dup: 0, skipped: 0 };
const threadFirstSeen = new Map(); // thread -> {file, started}
const threadFiles = new Map();

function textOf(payload) {
  const c = payload.content;
  if (typeof c === 'string') return c;
  if (Array.isArray(c)) {
    return c.map(x => (typeof x === 'string' ? x : (x && (x.text || x.input_text || x.output_text)) || '')).join('\n');
  }
  return '';
}

for (const { fp, f, thread, started } of files) {
  if (!threadFiles.has(thread)) threadFiles.set(thread, []);
  threadFiles.get(thread).push(f);
  const data = fs.readFileSync(fp, 'utf8');
  for (const line of data.split('\n')) {
    if (!line.trim()) continue;
    stats.lines++;
    let j;
    try { j = JSON.parse(line); } catch { continue; }
    if (j.type !== 'response_item') continue;
    const p = j.payload;
    if (!p || p.type !== 'message') continue;
    if (p.role !== 'user' && p.role !== 'assistant') continue;
    const text = textOf(p).trim();
    if (!text) { stats.skipped++; continue; }
    if (SKIP_PREFIXES.some(pre => text.startsWith(pre))) { stats.skipped++; continue; }
    const key = p.id || `${j.timestamp}|${text.length}|${text.slice(0, 300)}`;
    if (seen.has(key)) { stats.dup++; continue; }
    seen.add(key);
    stats.kept++;
    items.push({ ts: j.timestamp || p.timestamp || '', thread, role: p.role, text: p.role === 'user' ? unwrapRequest(text) : text });
    if (!threadFirstSeen.has(thread)) threadFirstSeen.set(thread, { file: f, started });
  }
}
items.sort((a, b) => (a.ts < b.ts ? -1 : a.ts > b.ts ? 1 : 0));

// Identify main thread (most messages) vs subagent threads
const perThread = new Map();
for (const it of items) perThread.set(it.thread, (perThread.get(it.thread) || 0) + 1);
const mainThread = [...perThread.entries()].sort((a, b) => b[1] - a[1])[0]?.[0];

const CAP = 6000;
const fmt = ts => ts ? ts.replace('T', ' ').replace(/\.\d+Z$/, ' UTC') : '?';
function renderRole(r) { return r === 'user' ? '**🧑 用户**' : '**🤖 Codex**'; }

let out = [];
out.push(`# Codex 项目会话合并记录 — ${targetCwd}`);
out.push('');
out.push(`> 由 \`tools/merge-codex-sessions.mjs\` 从 ~/.codex/sessions 的 rollout JSONL 提取 user/assistant 消息、跨 resume 去重后按时间合并。`);
out.push(`> 生成时间：${new Date().toISOString()}；扫描行数 ${stats.lines}，保留消息 ${stats.kept}，去重丢弃 ${stats.dup}，过滤注入上下文 ${stats.skipped}。`);
out.push(`> 主线 thread：\`${mainThread}\`；其余 thread 为其派生的子会话/子代理。`);
out.push('');
out.push('## 文件清单');
out.push('');
out.push('| 开始时间 | thread | 消息数 | 角色 | rollout 文件 |');
out.push('|---|---|---|---|---|');
for (const [thread, cnt] of [...perThread.entries()].sort((a, b) => b[1] - a[1])) {
  const info = threadFirstSeen.get(thread);
  out.push(`| ${fmt(info?.started)} | \`${thread.slice(0, 13)}…\` | ${cnt} | ${thread === mainThread ? '主线' : '子会话'} | ${(threadFiles.get(thread) || []).join('<br>')} |`);
}
out.push('');
out.push('---');
out.push('');
out.push(`# 主线会话（thread ${mainThread}）`);
out.push('');
// Render: main thread first (chronological), then subagent threads grouped
function renderThread(thread, title) {
  out.push(title);
  out.push('');
  for (const it of items.filter(x => x.thread === thread)) {
    let t = it.text;
    let trunc = '';
    if (t.length > CAP) { t = t.slice(0, CAP); trunc = `\n> …（截断，原文 ${it.text.length} 字符）`; }
    out.push(`### ${fmt(it.ts)} ${renderRole(it.role)}`);
    out.push('');
    out.push(t);
    if (trunc) out.push(trunc);
    out.push('');
  }
}
renderThread(mainThread, '');
const subs = [...perThread.keys()].filter(t => t !== mainThread);
if (subs.length) {
  out.push('---');
  out.push('');
  out.push('# 子会话 / 子代理记录');
  subs.sort((a, b) => (threadFirstSeen.get(a)?.started || '') < (threadFirstSeen.get(b)?.started || '') ? -1 : 1);
  for (const t of subs) {
    out.push('');
    renderThread(t, `## 子会话 \`${t}\`（始于 ${fmt(threadFirstSeen.get(t)?.started)}，${perThread.get(t)} 条消息）`);
  }
}
fs.mkdirSync(path.dirname(outFile), { recursive: true });
fs.writeFileSync(outFile, out.filter(x => x !== null).join('\n'), 'utf8');
const kb = Math.round(fs.statSync(outFile).size / 1024);
console.error(`written ${outFile} (${kb} KB), threads=${perThread.size}, main=${mainThread}`);
