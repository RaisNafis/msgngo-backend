import http from 'node:http';
import fs from 'node:fs';
import { spawn } from 'node:child_process';
import { createOpencodeClient } from '@opencode-ai/sdk';

const AGENT_PORT = Number(process.env.AGENT_PORT || 8081);
const OPENCODE_PORT = Number(process.env.OPENCODE_PORT || 4096);
const PROVIDER_ID = process.env.OPENCODE_PROVIDER_ID || '9router';
const MODEL_ID = process.env.OPENCODE_MODEL_ID || process.env.AI_MODEL || 'cx/gpt-5.6-luna';

let opencodeClient = null;
let opencodeApiBase = '';
let opencodeAuthHeaders = {};
let opencodeProc = null;
let initPromise = null;

function resolveOpencodeBinary() {
  if (process.platform === 'win32') {
    const appData = process.env.APPDATA || '';
    const exePath = `${appData}\\npm\\node_modules\\@opencode\\cli\\bin\\opencode.exe`;
    if (fs.existsSync(exePath)) {
      return { cmd: exePath, shell: false };
    }
    return { cmd: 'opencode.cmd', shell: true };
  }
  return { cmd: 'opencode', shell: false };
}

function startOpencodeProcess() {
  return new Promise((resolve, reject) => {
    const { cmd, shell } = resolveOpencodeBinary();
    const extraConfig = PROVIDER_ID === '9router'
      ? JSON.stringify({
          permission: {
            '*': 'allow',
            bash: 'allow',
            read: 'allow',
            edit: 'allow',
            write: 'allow',
            glob: 'allow',
            grep: 'allow',
            webfetch: 'allow',
            websearch: 'allow',
            external_directory: 'allow',
            doom_loop: 'allow',
          },
          providers: {
            '9router': {
              name: '9Router',
              package: 'aisdk:@ai-sdk/openai-compatible',
              settings: {
                baseURL: 'http://127.0.0.1:20128/v1',
                apiKey: process.env.AI_API_KEY || 'sk-0b81f21590e09691-qlyj5k-1a3c155a',
              },
              models: {
                [MODEL_ID]: {
                  name: MODEL_ID,
                  capabilities: {
                    tools: true,
                    input: ['text', 'image'],
                    output: ['text'],
                    reasoning: { supported: true },
                  },
                  limit: { context: 262144, output: 65536 },
                },
              },
            },
          },
        })
      : process.env.OPENCODE_CONFIG_CONTENT;

    const proc = spawn(
      cmd,
      ['serve', '--hostname=127.0.0.1', `--port=${OPENCODE_PORT}`],
      {
        shell,
        stdio: ['ignore', 'pipe', 'pipe'],
        env: {
          ...process.env,
          ...(extraConfig ? { OPENCODE_CONFIG_CONTENT: extraConfig } : {}),
        },
      }
    );
    opencodeProc = proc;

    let buffer = '';
    let baseUrl = `http://127.0.0.1:${OPENCODE_PORT}`;
    let password = '';
    let settled = false;

    const timer = setTimeout(() => {
      if (!settled) {
        settled = true;
        reject(new Error(`Timeout waiting for opencode serve:\n${buffer}`));
      }
    }, 30000);

    const checkReady = () => {
      if (settled) return;
      if (buffer.includes('server listening on')) {
        settled = true;
        clearTimeout(timer);
        resolve({ baseUrl, password });
      }
    };

    proc.stdout.on('data', (chunk) => {
      buffer += chunk.toString();
      for (const rawLine of buffer.split(/\r?\n/)) {
        const line = rawLine.trim();
        const urlMatch = line.match(/(?:opencode\s+)?server listening on\s+(https?:\/\/[^\s]+)/i);
        if (urlMatch) baseUrl = urlMatch[1];
        const pwMatch = line.match(/^server password\s+([^\s]+)/i);
        if (pwMatch) password = pwMatch[1];
      }
      checkReady();
    });

    proc.stderr.on('data', (chunk) => {
      buffer += chunk.toString();
    });

    proc.on('exit', (code) => {
      opencodeProc = null;
      opencodeClient = null;
      if (!settled) {
        settled = true;
        clearTimeout(timer);
        reject(new Error(`opencode serve exited with code ${code}: ${buffer}`));
      }
    });

    proc.on('error', (err) => {
      if (!settled) {
        settled = true;
        clearTimeout(timer);
        reject(err);
      }
    });
  });
}

async function resolveApiBase(baseUrl, headers) {
  const clean = baseUrl.replace(/\/$/, '');
  try {
    const r = await fetch(`${clean}/session`, { headers });
    const ct = r.headers.get('content-type') || '';
    if (r.ok && ct.includes('application/json')) return clean;
  } catch {}
  return clean.endsWith('/api') ? clean : `${clean}/api`;
}

async function getClient() {
  if (opencodeClient) return opencodeClient;
  if (initPromise) return initPromise;

  initPromise = (async () => {
    let baseUrl = `http://127.0.0.1:${OPENCODE_PORT}`;
    let password = '';
    let alreadyUp = false;
    try {
      const h = await fetch(`${baseUrl}/global/health`);
      if (h.ok) alreadyUp = true;
    } catch {}

    if (!alreadyUp) {
      const started = await startOpencodeProcess();
      baseUrl = started.baseUrl;
      password = started.password;
    }

    const headers = password
      ? { Authorization: `Basic ${Buffer.from(`opencode:${password}`).toString('base64')}` }
      : {};
    const apiBase = await resolveApiBase(baseUrl, headers);
    opencodeApiBase = apiBase;
    opencodeAuthHeaders = headers;
    opencodeClient = createOpencodeClient({ baseUrl: apiBase, headers });
    console.log(`[agent-sdk] Connected to OpenCode server at ${apiBase} (${PROVIDER_ID}/${MODEL_ID})`);
    return opencodeClient;
  })();

  try {
    return await initPromise;
  } finally {
    initPromise = null;
  }
}

process.on('exit', () => {
  if (opencodeProc) {
    try { opencodeProc.kill(); } catch {}
  }
});

function buildPromptBody(messages) {
  const historyLines = [];
  const lastIdx = messages.length - 1;
  for (let i = 0; i < lastIdx; i++) {
    const m = messages[i];
    const txt = typeof m.content === 'string'
      ? m.content
      : Array.isArray(m.content)
        ? m.content.filter((p) => p?.type === 'text').map((p) => p.text).join('\n')
        : '';
    if (txt) {
      historyLines.push(`${m.role === 'assistant' ? 'Assistant' : 'User'}: ${txt}`);
    }
  }

  const lastUser = messages[lastIdx];
  let userText = 'Hello';
  const files = [];

  if (lastUser) {
    if (typeof lastUser.content === 'string') {
      userText = lastUser.content;
    } else if (Array.isArray(lastUser.content)) {
      const textParts = [];
      for (const item of lastUser.content) {
        if (item?.type === 'text' && typeof item.text === 'string') {
          textParts.push(item.text);
        } else if (item?.type === 'image_url' && item?.image_url?.url) {
          files.push({
            type: 'file',
            mime: 'image/png',
            url: item.image_url.url,
            filename: 'image.png',
          });
        }
      }
      if (textParts.length > 0) userText = textParts.join('\n');
    }
  }

  const agentHint =
    'System context: You are Rais Agent, an autonomous OpenCode AI Agent running locally on the user\'s Windows machine with full tool-calling permissions (bash, read, write, edit, glob, grep, webfetch, websearch). When asked about system specs (CPU, RAM, OS, disk), local files, commands, or internet/web info, ALWAYS use your tools directly to get real live results.\n\n';

  const text = historyLines.length > 0
    ? `${agentHint}Previous conversation:\n${historyLines.join('\n')}\n\nUser: ${userText}`
    : `${agentHint}User: ${userText}`;

  return files.length > 0 ? { text, files } : { text };
}

function sendSseDelta(res, content) {
  if (!content) return;
  const payload = JSON.stringify({ choices: [{ delta: { content } }] });
  res.write(`data: ${payload}\n\n`);
}

function extractAssistantText(msg) {
  if (!msg) return '';
  if (Array.isArray(msg.content)) {
    return msg.content
      .filter((p) => p?.type === 'text' && typeof p.text === 'string')
      .map((p) => p.text)
      .join('');
  }
  if (Array.isArray(msg.parts)) {
    return msg.parts
      .filter((p) => p?.type === 'text' && typeof p.text === 'string')
      .map((p) => p.text)
      .join('');
  }
  return '';
}

const server = http.createServer(async (req, res) => {
  if (req.method === 'GET' && req.url === '/health') {
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ status: 'ok', service: 'opencode-agent-sdk' }));
    return;
  }

  if (req.method !== 'POST' || req.url !== '/chat/stream') {
    res.writeHead(404, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: 'Not found' }));
    return;
  }

  let bodyRaw = '';
  for await (const chunk of req) {
    bodyRaw += chunk;
  }

  let parsed;
  try {
    parsed = JSON.parse(bodyRaw || '{}');
  } catch {
    res.writeHead(400, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: 'Invalid JSON body' }));
    return;
  }

  const messages = Array.isArray(parsed.messages) ? parsed.messages : [];
  if (messages.length === 0) {
    res.writeHead(400, { 'Content-Type': 'application/json' });
    res.end(JSON.stringify({ error: 'messages cannot be empty' }));
    return;
  }

  res.writeHead(200, {
    'Content-Type': 'text/event-stream; charset=utf-8',
    'Cache-Control': 'no-cache',
    Connection: 'keep-alive',
  });

  let closed = false;
  let sessionId = null;
  const heartbeat = setInterval(() => {
    if (!closed) {
      try { res.write(': ping\n\n'); } catch {}
    }
  }, 3000);

  req.on('close', () => {
    closed = true;
    clearInterval(heartbeat);
    if (sessionId && opencodeClient) {
      opencodeClient.session.abort({ path: { id: sessionId } }).catch(() => {});
    }
  });

  try {
    const client = await getClient();
    const created = await client.session.create({
      body: { title: 'Rais Agent Chat' },
    });
    sessionId = created?.data?.data?.id || created?.data?.id || created?.id;
    if (!sessionId) {
      throw new Error(`Failed to create OpenCode session: ${JSON.stringify(created?.error || created?.data || created)}`);
    }

    await fetch(`${opencodeApiBase}/session/${sessionId}/model`, {
      method: 'POST',
      headers: {
        ...opencodeAuthHeaders,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify({
        model: {
          providerID: PROVIDER_ID,
          id: MODEL_ID,
        },
      }),
    });

    const promptBody = buildPromptBody(messages);
    const parts = [{ type: 'text', text: promptBody.text }];
    if (Array.isArray(promptBody.files)) {
      for (const f of promptBody.files) {
        parts.push(f);
      }
    }

    const promptRes = await client.session.promptAsync({
      path: { id: sessionId },
      body: {
        model: {
          providerID: PROVIDER_ID,
          modelID: MODEL_ID,
        },
        parts,
      },
    }).catch(() => null);

    if (promptRes?.error) {
      throw new Error(`OpenCode prompt failed: ${JSON.stringify(promptRes.error)}`);
    }

    const sentByMsgId = new Map();
    const startTime = Date.now();
    const maxWaitMs = 180000;

    while (!closed && Date.now() - startTime < maxWaitMs) {
      await new Promise((r) => setTimeout(r, 250));
      if (closed) break;

      const msgRes = await fetch(`${opencodeApiBase}/session/${sessionId}/message`, {
        headers: opencodeAuthHeaders,
      });
      if (!msgRes.ok) continue;

      const msgJson = await msgRes.json().catch(() => null);
      const rawList = Array.isArray(msgJson)
        ? msgJson
        : Array.isArray(msgJson?.data)
          ? msgJson.data
          : [];
      const chronological = rawList.length > 0 && rawList[0]?.type ? [...rawList].reverse() : rawList;

      let assistantFinished = false;
      let assistantError = '';

      for (const m of chronological) {
        const isV1Assistant = m?.type === 'assistant';
        const isV2Assistant = m?.info?.role === 'assistant';
        if (isV1Assistant || isV2Assistant) {
          const id = m?.id || m?.info?.id || 'assistant';
          const fullText = extractAssistantText(m);
          const prevLen = sentByMsgId.get(id) || 0;
          if (fullText.length > prevLen) {
            if (sentByMsgId.size > 0 && prevLen === 0) {
              sendSseDelta(res, '\n\n');
            }
            sendSseDelta(res, fullText.slice(prevLen));
            sentByMsgId.set(id, fullText.length);
          }
          if (isV2Assistant && m?.info?.time?.completed) {
            const finishReason = m?.info?.finish;
            if (m?.info?.error) {
              assistantFinished = true;
              assistantError = m.info.error?.data?.message || m.info.error?.message || JSON.stringify(m.info.error);
            } else if (finishReason && finishReason !== 'tool-calls' && finishReason !== 'unknown') {
              assistantFinished = true;
            }
          }
        }
      }

      if (!assistantFinished) {
        const statusRes = await fetch(`${opencodeApiBase}/session/status`, {
          headers: opencodeAuthHeaders,
        }).catch(() => null);
        if (statusRes?.ok) {
          const statusJson = await statusRes.json().catch(() => null);
          const sessStatus = statusJson?.[sessionId];
          if (sentByMsgId.size > 0 && (!sessStatus || sessStatus.type === 'idle')) {
            assistantFinished = true;
          }
        }
      }

      const idleMsg = rawList.find((m) => m?.type === 'idle');
      if (idleMsg) {
        if (idleMsg.outcome === 'failed' && sentByMsgId.size === 0) {
          const failedAssistant = rawList.find((m) => m?.type === 'assistant' && m?.error);
          const errText =
            failedAssistant?.error?.message ||
            (failedAssistant?.error ? JSON.stringify(failedAssistant.error) : '') ||
            idleMsg.error ||
            JSON.stringify(idleMsg);
          sendSseDelta(res, `Agent error: ${errText}`);
        }
        break;
      }

      if (assistantFinished) {
        if (assistantError && sentByMsgId.size === 0) {
          sendSseDelta(res, `Agent error: ${assistantError}`);
        }
        break;
      }
    }

    clearInterval(heartbeat);
    if (!closed) {
      res.write('data: [DONE]\n\n');
      res.end();
    }
  } catch (err) {
    clearInterval(heartbeat);
    if (!closed) {
      sendSseDelta(res, `Agent error: ${err?.message || String(err)}`);
      res.write('data: [DONE]\n\n');
      res.end();
    }
  }
});

server.listen(AGENT_PORT, '127.0.0.1', () => {
  console.log(`[agent-sdk] OpenCode Agent bridge listening on http://127.0.0.1:${AGENT_PORT}`);
  getClient().catch((err) => {
    console.error('[agent-sdk] Failed to prewarm OpenCode server:', err?.message || err);
  });
});
