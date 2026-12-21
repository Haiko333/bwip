// bwip web : reçoit les mesures en direct (SSE /api/run) et les dessine comme la TUI.

const $ = (id) => document.getElementById(id);
const reduced = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches;
const fr = (v, d = 1) => v.toLocaleString('fr-FR', { minimumFractionDigits: d, maximumFractionDigits: d, useGrouping: false });
const rate = (v) => (v >= 1000 ? fr(v, 0) : fr(v, 1));
const ms = (v) => (v >= 10 ? fr(v, 0) : fr(v, 1));
const HIDDEN = '•••';
const PALETTES = ['auto', 'craie', 'nuit', 'ambre'];
const LABELS = { meta: 'connexion', dns: 'dns', idle: 'latence au repos', download: 'téléchargement', upload: 'envoi', loss: 'perte de paquets', trace: 'chemin', mtu: 'mtu' };

const store = {
    get(k) { try { return localStorage.getItem(k); } catch { return null; } },
    set(k, v) { try { localStorage.setItem(k, v); } catch { /* navigation privée : on garde en mémoire */ } },
};

// Jeton remis par `bwip web` dans l'URL ; exigé par toutes les routes /api.
const TOKEN = new URLSearchParams(location.search).get('t') ?? '';
const api = (path) => fetch(path, { headers: { 'X-Bwip-Token': TOKEN } });

let state;
let source = null;
let expected = 80;
let privacy = false;

function fresh() {
    return { down: [], up: [], latency: [], hops: [], connection: null, dns: null, loss: null, mtu: null, skipped: [], report: null, error: null, phase: null };
}

// --- Graphes en points (DESIGN.md § 5 : jamais de braille dans le DOM) ---------------------
function dotPlot(canvas, values, { max, mode = 'area', pitch = 5, total, off = 0.12 }) {
    const dpr = window.devicePixelRatio || 1;
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (!w || !h) return;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
        canvas.width = Math.round(w * dpr);
        canvas.height = Math.round(h * dpr);
    }
    const ctx = canvas.getContext('2d');
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = getComputedStyle(canvas).color;
    const cols = Math.floor(w / pitch), rows = Math.floor(h / pitch), r = pitch * 0.32;
    const span = Math.max(total ?? values.length, values.length, 1);
    const shown = Math.round((values.length / span) * cols);
    for (let c = 0; c < cols; c++) {
        let lit = -1;
        if (c < shown && values.length) {
            const v = values[Math.min(values.length - 1, Math.floor((c / Math.max(1, shown)) * values.length))];
            lit = Math.min(rows - 1, Math.round((v / max) * (rows - 1)));
        }
        for (let y = 0; y < rows; y++) {
            ctx.globalAlpha = (mode === 'area' ? y <= lit : y === lit) ? 1 : off;
            ctx.beginPath();
            ctx.arc(c * pitch + pitch / 2, h - (y * pitch + pitch / 2), r, 0, Math.PI * 2);
            ctx.fill();
        }
    }
    ctx.globalAlpha = 1;
}

const scale = (values, floor) => Math.max(floor, ...values) * 1.1;
const median = (v) => {
    if (!v.length) return null;
    const s = [...v].sort((a, b) => a - b);
    const m = s.length >> 1;
    return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};

// --- Décryptage des valeurs à la fin du test --------------------------------------------
const GLYPHS = '0123456789#%/<>*';
function decode(el, text) {
    el.textContent = text;
    if (reduced()) return;
    const start = performance.now();
    const step = (now) => {
        const p = Math.min(1, (now - start) / 700);
        const fixed = Math.floor(p * text.length);
        el.textContent = [...text].map((ch, i) => (i < fixed || !/\d/.test(ch) ? ch : GLYPHS[(Math.random() * GLYPHS.length) | 0])).join('');
        if (p < 1) requestAnimationFrame(step);
    };
    requestAnimationFrame(step);
}

// --- Rendu ---------------------------------------------------------------------------
function setText(id, text) {
    $(id).textContent = text;
}

function skippedReason(phase) {
    return state.skipped.find((s) => s.phase === phase)?.reason;
}

function pending(phase) {
    const reason = skippedReason(phase);
    if (reason) return `non mesuré : ${reason}`;
    return state.phase === phase ? 'en cours…' : '—';
}

function renderHead() {
    const c = state.connection;
    setText('m-server', c?.colo ? `Cloudflare ${c.colo}` : 'Cloudflare');
    setText('m-isp', privacy ? HIDDEN : c?.isp ? `${c.isp}${c.asn ? ` AS${c.asn}` : ''}` : '—');
    const st = $('state');
    st.classList.toggle('is-bad', Boolean(state.error));
    if (state.error) st.textContent = `échec : ${state.error}`;
    else if (state.phase) st.textContent = `${LABELS[state.phase] ?? state.phase}…`;
    else if (state.report) st.textContent = `terminé en ${fr(state.report.seconds, 1)} s`;
    $('k-json').disabled = !state.report;
}

function renderRates() {
    for (const [dir, key, floor] of [['down', 'download', 10], ['up', 'upload', 10]]) {
        const samples = state[dir];
        const final = state.report?.[key];
        const reason = skippedReason(key);
        if (!state.report) {
            const tail = samples.slice(-5);
            setText(`v-${dir}`, reason ? '—' : tail.length ? rate(tail.reduce((a, b) => a + b, 0) / tail.length) : '…');
        }
        setText(`peak-${dir}`, final ? `pic ${rate(final.peak)} · ${final.streams} flux` : reason ? `non mesuré : ${reason}` : '');
        dotPlot($(`p-${dir}`), samples, { max: scale(samples, floor), total: state.report ? samples.length : expected });
    }
}

function renderLatency() {
    const lat = state.latency.map((l) => l.ms);
    dotPlot($('p-lat'), lat, { max: scale(lat, 40), mode: 'line', total: state.report ? lat.length : 20 + expected });
    if (state.report) return;
    const idle = median(state.latency.filter((l) => l.phase === 'idle').map((l) => l.ms));
    const loaded = [median(state.latency.filter((l) => l.phase === 'download').map((l) => l.ms)), median(state.latency.filter((l) => l.phase === 'upload').map((l) => l.ms))].filter((v) => v != null);
    setText('v-idle', idle != null ? ms(idle) : '…');
    setText('v-loaded', loaded.length ? ms(Math.max(...loaded)) : '…');
}

function renderDiag() {
    const c = state.connection;
    const r = state.report;
    const grade = $('d-grade');
    if (r?.latency.grade) {
        const g = r.latency.grade;
        const level = g === 'A+' || g === 'A' ? 'good' : g === 'B' ? 'warn' : 'bad';
        grade.innerHTML = `<span class="grade is-${level}"></span> <span></span>`;
        grade.children[0].textContent = g;
        grade.children[1].textContent = `+${ms(r.latency.increase ?? 0)} ms sous charge`;
    } else {
        grade.textContent = state.phase ? 'en cours…' : r?.latency.note ?? '—';
    }
    setText('d-loss', state.loss ? `${fr(state.loss.percent, 1)} % sur ${state.loss.sent} paquets` : pending('loss'));
    setText('d-dns', state.dns ? `${ms(state.dns.cold_ms)} ms${state.dns.resolver ? ` · ${privacy ? HIDDEN : state.dns.resolver}` : ''}` : pending('dns'));
    setText('d-mtu', state.mtu ? `${state.mtu.bytes} octets` : pending('mtu'));
    setText('d-tls', c?.tls ? `${c.tls} · ${c.http ?? ''}` : '—');
    setText('d-ip', privacy ? HIDDEN : c?.client_ip ?? '—');
    setText('d-iface', privacy ? HIDDEN : c?.interface ? `${c.interface}${c.local_ip ? ` (${c.local_ip})` : ''}` : '—');
    setText('d-vpn', c ? (c.vpn ? 'oui, probablement' : 'non') : '—');
    setText('v-loss', state.loss ? fr(state.loss.percent, 1) : state.report ? '—' : '…');
}

function renderSay() {
    const say = $('say');
    say.className = 'say';
    if (state.error) {
        say.classList.add('is-bad');
        say.textContent = 'Le test n’a pas pu aller au bout';
        setText('say-detail', `${state.error} R pour relancer.`);
    } else if (state.report) {
        say.classList.add(`is-${state.report.verdict.level}`);
        say.textContent = state.report.verdict.title;
        setText('say-detail', state.report.verdict.detail);
    }
}

function renderHops() {
    const list = $('hops');
    const server = state.connection?.server_ip;
    setText('hops-count', state.hops.length ? `${state.hops.length} saut${state.hops.length > 1 ? 's' : ''}` : pending('trace'));
    if (!state.hops.length) return;
    list.textContent = '';
    for (const h of state.hops) {
        const li = document.createElement('li');
        const name = h.reached ? `${server ?? 'serveur'} (serveur)` : !h.addr ? '* pas de réponse' : privacy ? (h.ttl === 1 ? `${HIDDEN} (box)` : HIDDEN) : h.ttl === 1 ? `${h.addr} (box)` : h.addr;
        const cells = [['n', String(h.ttl)], [h.addr || h.reached ? '' : 'none', name], ['ms', h.rtt_ms != null ? `${fr(h.rtt_ms, 1)} ms` : '']];
        for (const [cls, text] of cells) {
            const span = document.createElement('span');
            if (cls) span.className = cls;
            span.textContent = text;
            li.append(span);
        }
        const bar = document.createElement('span');
        bar.className = 'bar';
        bar.style.width = h.rtt_ms != null ? `${Math.min(100, Math.max(4, h.rtt_ms * 3))}%` : '0';
        li.append(bar);
        list.append(li);
    }
}

let history = [];
function renderHistory() {
    const values = history.map((e) => e.down ?? 0);
    dotPlot($('p-hist'), values, { max: scale(values, 10), pitch: 6 });
    const date = (unix) => new Date(unix * 1000).toLocaleString('fr-FR', { day: '2-digit', month: '2-digit', hour: '2-digit', minute: '2-digit' });
    setText('h-hist', history.length ? `${history.length} derniers tests` : 'derniers tests');
    setText('hist-first', history.length ? date(history[0].started_at) : 'Pas encore d’historique.');
    setText('hist-last', history.length > 1 ? date(history.at(-1).started_at) : '');
    const body = $('hist-body');
    body.textContent = '';
    for (const e of [...history].reverse()) {
        const tr = document.createElement('tr');
        const opt = (v, f) => (v == null ? '—' : f(v));
        for (const text of [date(e.started_at), opt(e.down, rate), opt(e.up, rate), opt(e.idle_ms, (v) => `${ms(v)} ms`), opt(e.loaded_ms, (v) => `${ms(v)} ms`), e.grade ?? '—', opt(e.loss, (v) => `${fr(v, 1)} %`)]) {
            const td = document.createElement('td');
            td.textContent = text;
            tr.append(td);
        }
        body.append(tr);
    }
}

let frame = 0;
function render() {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => {
        renderHead();
        renderRates();
        renderLatency();
        renderDiag();
        renderSay();
        renderHops();
    });
}

function finish(report) {
    state.report = report;
    state.phase = null;
    state.down = report.download?.samples ?? state.down;
    state.up = report.upload?.samples ?? state.up;
    state.hops = report.trace;
    setText('m-time', new Date(report.started_at * 1000).toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' }));
    const lat = report.latency;
    const loaded = [lat.loaded_down?.median, lat.loaded_up?.median].filter((v) => v != null);
    const values = [
        ['v-down', report.download ? rate(report.download.mbps) : '—'],
        ['v-up', report.upload ? rate(report.upload.mbps) : '—'],
        ['v-idle', lat.idle ? ms(lat.idle.median) : '—'],
        ['v-loaded', loaded.length ? ms(Math.max(...loaded)) : '—'],
        ['v-jitter', lat.idle ? fr(lat.idle.jitter, 1) : '—'],
    ];
    for (const [id, text] of values) decode($(id), text);
    $('v-loaded').classList.toggle('bad', ['C', 'D', 'F'].includes(lat.grade));
    loadHistory();
}

// --- Test -------------------------------------------------------------------------------
function run() {
    source?.close();
    state = fresh();
    if (!TOKEN) {
        state.error = 'adresse incomplète : ouvre le lien affiché par bwip web dans le terminal (il finit par ?t=…).';
        render();
        return;
    }
    for (const id of ['v-down', 'v-up', 'v-idle', 'v-loaded', 'v-jitter', 'v-loss']) setText(id, '…');
    $('say').className = 'say';
    setText('say', 'Mesure en cours');
    setText('say-detail', 'La lecture du test s’affiche à la fin : débit, réactivité sous charge, pertes.');
    $('hops').innerHTML = '<li><span class="n"></span><span class="none">Le chemin est mesuré en fin de test.</span></li>';
    render();
    source = new EventSource(`/api/run?t=${encodeURIComponent(TOKEN)}`);
    source.onmessage = (msg) => {
        let e;
        try { e = JSON.parse(msg.data); } catch { return; }
        switch (e.type) {
            case 'phase': state.phase = e.phase; break;
            case 'connection': state.connection = e.connection; break;
            case 'dns': state.dns = e.dns; break;
            case 'latency': state.latency.push(e); break;
            case 'throughput': state[e.direction === 'down' ? 'down' : 'up'].push(e.mbps); break;
            case 'loss': state.loss = e.loss; break;
            case 'hop': state.hops.push(e.hop); break;
            case 'mtu': state.mtu = e.mtu; break;
            case 'skipped': state.skipped.push(e.skipped); break;
            case 'done': source.close(); finish(e.report); break;
            case 'failed': source.close(); state.error = e.message; state.phase = null; break;
        }
        render();
    };
    let received = false;
    source.addEventListener('message', () => { received = true; }, { once: true });
    source.onerror = () => {
        if (state.report || state.error) return;
        source.close();
        state.error = received
            ? 'connexion perdue avec bwip (le terminal a-t-il été fermé ?)'
            : 'un test est déjà en cours, peut-être dans un autre onglet. Ferme-le puis R pour relancer.';
        state.phase = null;
        render();
    };
}

async function loadHistory() {
    try {
        const r = await api('/api/history');
        if (r.ok) history = await r.json();
    } catch { /* historique facultatif */ }
    renderHistory();
}

// --- Préférences ------------------------------------------------------------------------
function applyPalette(p) {
    document.documentElement.dataset.palette = p;
    setText('pal-name', p);
    store.set('bwip-palette', p);
    render();
    renderHistory();
}

function applyPrivacy(on) {
    privacy = on;
    setText('priv-name', on ? 'oui' : 'non');
    $('k-priv').setAttribute('aria-pressed', String(on));
    render();
}

async function copyJson() {
    if (!state.report) return;
    const report = structuredClone(state.report);
    if (privacy) {
        Object.assign(report.connection, { client_ip: null, local_ip: null, isp: null, asn: null, city: null, country: null, interface: null });
        if (report.dns) report.dns.resolver = null;
        report.trace.forEach((h) => (h.addr = null));
    }
    try {
        await navigator.clipboard.writeText(JSON.stringify(report, null, 2));
        setText('state', 'JSON copié dans le presse-papiers');
    } catch {
        setText('state', 'copie refusée par le navigateur');
    }
}

$('k-run').addEventListener('click', run);
$('k-pal').addEventListener('click', () => applyPalette(PALETTES[(PALETTES.indexOf(document.documentElement.dataset.palette) + 1) % PALETTES.length]));
$('k-priv').addEventListener('click', () => applyPrivacy(!privacy));
$('k-hist').addEventListener('click', () => $('history').showModal());
$('k-json').addEventListener('click', copyJson);
addEventListener('keydown', (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.target.closest('input, textarea')) return;
    const actions = { r: 'k-run', c: 'k-pal', p: 'k-priv', h: 'k-hist', j: 'k-json' };
    const id = actions[e.key.toLowerCase()];
    if (id && !$(id).disabled) $(id).click();
});
addEventListener('resize', () => { render(); renderHistory(); });

(async () => {
    try {
        const cfg = await (await api('/api/config')).json();
        expected = Math.round((cfg.seconds ?? 8) * 10);
        privacy = Boolean(cfg.privacy);
        applyPalette(cfg.palette_forced ? cfg.palette : store.get('bwip-palette') ?? cfg.palette ?? 'auto');
    } catch {
        applyPalette(store.get('bwip-palette') ?? 'auto');
    }
    applyPrivacy(privacy);
    loadHistory();
    run();
})();
