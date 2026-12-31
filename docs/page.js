/* The page about one of the four versions of minikv. Everything it shows comes from docs/data.js.
 *
 * Text from the data only ever reaches the page as text nodes (see `h`), never as HTML.
 * docs/bundle-page.py puts this file into one HTML file and expects exactly one import line.
 * The diagrams work as on the page of github.com/radumarias/machined. */
import { register, run, mount as mountActions } from './vendor/mermaid-actions/mermaid-actions.js';

const D = window.MINIKV;
const REPO = D.repo;
const RENDERER = 'https://cdn.jsdelivr.net/npm/pele@1.10.0/dist/esm/';
const $ = id => document.getElementById(id);
const calm = matchMedia('(prefers-reduced-motion: reduce)');

// ---------------------------------------------------------------- small helpers

/** An element. Strings become text nodes, so nothing from the data is read as HTML. */
function h(tag, attrs = {}, ...children) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else el.setAttribute(k, v === true ? '' : v);
  }
  el.append(...children.flat(Infinity).filter(c => c !== null && c !== undefined && c !== false));
  return el;
}
/** `code` in the data's own notes. */
const rich = text => String(text).split('`').map((t, i) => (i % 2 ? h('code', {}, t) : t));
const upper = t => t.charAt(0).toUpperCase() + t.slice(1);
const count = n => Number(n).toLocaleString('en-US');
const plural = (n, one, many = `${one}s`) => `${count(n)} ${n === 1 ? one : many}`;
const sum = a => a.reduce((x, y) => x + y, 0);
const dollars = n => `$${n.toFixed(2)}`;
const hours = m => (m < 90 ? `${Math.round(m)} min` : `${Math.floor(Math.round(m) / 60)} h ${Math.round(m) % 60} min`);
const joined = nodes => nodes.flatMap((n, i) => (i === 0 ? [n] : [i === nodes.length - 1 ? ' and ' : ', ', n]));
const commit = c => h('a', { href: `${REPO}/commit/${c}` }, h('code', {}, c));
const fact = (name, ...value) => h('div', {}, h('dt', {}, name), h('dd', {}, value));

function table(head, rows, cls) {
  return h('table', { class: cls },
    h('thead', {}, h('tr', {}, head.map(c => h('th', { scope: 'col', class: [c.num && 'num', c.here && 'here'].filter(Boolean).join(' ') || null }, c.name ?? c)))),
    h('tbody', {}, rows.map(r => h('tr', {}, r.map((c, i) => h(i ? 'td' : 'th', { scope: i ? null : 'row', class: [head[i].num && 'num', head[i].here && 'here'].filter(Boolean).join(' ') || null }, c))))));
}

// ---------------------------------------------------------------- the timeline

const ROLE = { person: 'The person, played by an AI', coder: 'Coding agent', other: 'Checking agent', auto: 'Record or merge' };
const WHERE = { code: 'the code', plan: 'the plan', test: 'a test' };
const found = D.requests.flatMap(r => r.found), missed = D.requests.flatMap(r => r.missed);
const points = n => `${count(n)} ${n === 1 ? 'point' : 'points'}`;
const GROUPS = [
  { id: 'all', name: 'All', n: found.length + missed.length },
  { id: 'found', name: 'Found while building', n: found.length },
  { id: 'missed', name: 'Still in it', n: missed.length },
];

const foundItem = f => h('li', { class: 'finding', id: f.id, 'data-group': 'found', tabindex: '-1' },
  h('h4', {}, h('span', { class: 'fid' }, f.id), ' ', rich(f.title)),
  h('p', {}, h('span', { class: 'tag' }, `Wrong was ${WHERE[f.where]}`), ' ', rich(f.text)),
  h('dl', { class: 'facts' }, fact('Found by', upper(f.by)), fact('Changed in', commit(f.commit))));

const missedItem = m => h('li', { class: 'finding missed', id: m.id, 'data-group': 'missed', tabindex: '-1' },
  h('h4', {}, h('span', { class: 'fid' }, m.id), ' ', rich(m.title)),
  h('p', {}, h('span', { class: 'tag' }, points(m.points)), ' ', rich(m.text)));

function timeline() {
  const all = D.requests.flatMap(r => r.commits);
  $('timeline-intro').textContent = `${plural(D.requests.length, 'request')}, one after the other, in ${plural(D.own_commits, 'commit')}. ${plural(found.length, 'mistake')} came up while it was built, in the code, in the plan or in a test. `
    + `${plural(missed.length, 'weak spot')} got through and ${missed.length === 1 ? 'is' : 'are'} still in the program. The times are UTC on December 29 and 30, 2026.`;
  $('phases').append(...D.requests.map(r => h('li', { class: 'phase role-coder', id: `request-${r.n}` },
    h('details', { open: r.n === D.open },
      h('summary', {},
        h('span', { class: 'when' }, r.commits[0].at.slice(3)), ' ',
        h('h3', {}, `${r.n}. ${r.title}`), ' ',
        h('span', { class: 'who' }, plural(r.commits.length, 'commit')), ' ',
        h('span', { class: 'marks' }, r.found.length ? `found ${r.found.length} while building` : 'nothing found while building', ' · ', r.missed.length ? `${r.missed.length} still in it` : 'nothing known in it')),
      h('div', { class: 'body' },
        h('p', {}, rich(r.what), ' ', h('a', { href: `${REPO}/blob/main/issues/${r.issue}` }, 'The request in full'),
          r.links.flatMap(([name, path]) => [', ', h('a', { href: `${REPO}/blob/main/${path}` }, name)]), '.'),
        h('p', {}, h('strong', {}, 'Model and effort: '), D.setup.line, '.'),
        r.note && h('p', {}, rich(r.note)),
        r.found.length > 0 && h('div', { 'data-list': 'found' }, h('h4', { class: 'group' }, 'Found while building'), h('ul', { class: 'findings' }, r.found.map(foundItem))),
        r.missed.length > 0 && h('div', { 'data-list': 'missed' }, h('h4', { class: 'group' }, 'Got through, and still in it'), h('ul', { class: 'findings' }, r.missed.map(missedItem))),
        h('details', { class: 'more' }, h('summary', {}, `The ${plural(r.commits.length, 'commit')} of this request`),
          h('ol', { class: 'commits' }, r.commits.map(c => h('li', { class: `role-${c.role}` }, h('span', { class: 'when' }, c.at.slice(3)), ' ', commit(c.hash), ' ', rich(c.subject),
            D.roles && h('span', { class: 'by' }, ` ${ROLE[c.role]}`)))),
          h('p', {}, h('a', { href: `${REPO}/compare/${r.before}...${r.commits.at(-1).hash}` }, 'All changes of this request at once'))))))));

  const phases = [...$('phases').children];
  const box = li => li.firstElementChild;
  const open = (which, on = true) => { for (const li of which) box(li).open = on; };
  function show(group) {
    for (const b of $('filter').children) b.setAttribute('aria-pressed', String(b.dataset.group === group.id));
    let inRequests = 0;
    for (const li of phases) {
      let left = 0;
      for (const part of li.querySelectorAll('[data-list]')) {
        part.hidden = group.id !== 'all' && part.dataset.list !== group.id;
        if (!part.hidden) left += part.querySelectorAll('.finding').length;
      }
      li.hidden = group.id !== 'all' && left === 0;
      if (group.id !== 'all' && left) open([li]);
      inRequests += left > 0;
    }
    $('filter-state').textContent = `${count(group.n)} in ${plural(inRequests, 'request')}.`;
  }
  $('filter').append(...GROUPS.map(g => h('button', { type: 'button', 'data-group': g.id, onclick: () => show(g) }, `${g.name} (${g.n})`)));
  show(GROUPS[0]);

  const button = $('open-all');
  const label = () => { button.textContent = phases.every(p => box(p).open) ? 'Close all requests' : 'Open all requests'; };
  button.onclick = () => open(phases, !phases.every(p => box(p).open));
  $('phases').addEventListener('toggle', label, true);
  label();

  // A link to F5 or #request-4 opens the request first, also when a filter hides it.
  function visit() {
    let id = location.hash.slice(1);
    try { id = decodeURIComponent(id); } catch { return; }
    const target = id ? $(id) : null, li = target?.closest('.phase');
    if (!li) return;
    if (li.hidden || target.closest('[hidden]')) show(GROUPS[0]);
    open([li]);
    target.scrollIntoView({ block: 'start' });
    if (target.matches('.finding')) target.focus({ preventScroll: true });
  }
  addEventListener('hashchange', visit);
  // A second click on the same link changes no hash, so listen for that too.
  document.addEventListener('click', e => {
    const a = e.target instanceof Element && e.target.closest('a[href^="#"]');
    if (a && a.getAttribute('href') === location.hash) setTimeout(visit);
  });
  setTimeout(visit);

  const by = new Map();
  for (const f of found) by.set(f.by, [...(by.get(f.by) ?? []), f]);
  $('finders').append(...[...by].sort((a, b) => b[1].length - a[1].length).map(([name, fs]) => h('li', {}, `${upper(name)}: ${fs.length} (`, joined(fs.map(f => h('a', { href: `#${f.id}` }, f.id))), ')')));
}

// ---------------------------------------------------------------- what got through, and what it cost

function weak() {
  const worst = [...missed].sort((a, b) => b.points - a.points);
  $('weak-intro').textContent = `${plural(missed.length, 'weak spot')}, ${points(sum(missed.map(m => m.points)))} in all. The points say how bad one is: 10 for data that is lost without a word, 6 for a wrong answer, 3 for being stuck, 1 for an annoyance, and half or less when it needs a rare moment.`;
  $('weak').append(table(['Points', 'What is wrong', 'Request'].map((name, i) => ({ name, num: i === 0 })),
    worst.map(m => [count(m.points), [h('a', { href: `#${m.id}` }, m.id), ' ', rich(m.title)], D.requests.find(r => r.missed.includes(m)).title])));
}

function setup() {
  $('setup').append(table(['Who', 'What it did', 'Sessions', 'Model', 'Effort'], D.setup.rows));
}

function costs() {
  const { ways, steps } = D.four, here = D.i;
  const mine = key => steps.map(s => s[key][here]);
  $('steps').append(table(['Step', 'Model and effort', ...['AI, at list price', 'Time the AI worked', 'Tests and checks', 'From request to finished', 'New weak spots', 'Clean code, 1 to 5', 'Lines of program / tests'].map(name => ({ name, num: true }))],
    [...steps.map((s, k) => [[h('strong', {}, `Step ${k + 1}: ${s.title}`), h('br'), s.what], D.setup.same, dollars(s.dollars[here]), hours(s.ai_minutes[here]), hours(s.check_minutes[here]), hours(s.whole_minutes[here]), points(s.weighted[here]), s.clean[here].toFixed(2), `${count(s.product[here])} / ${count(s.tests[here])}`]),
      [h('strong', {}, 'All together'), '', dollars(sum(mine('dollars'))), hours(sum(mine('ai_minutes'))), hours(sum(mine('check_minutes'))), hours(sum(mine('whole_minutes'))), points(sum(mine('weighted'))), `${(sum(mine('clean')) / steps.length).toFixed(2)} on average`, '']], 'costs'));

  const total = key => ways.map((_, i) => sum(steps.map(s => s[key][i])));
  const bars = (values, text) => values.map((v, i) => [text(v), h('span', { class: `bar role-${i === here ? 'person' : 'coder'}`, style: `width:${(100 * v / Math.max(...values)).toFixed(1)}%`, 'aria-hidden': 'true' })]);
  $('compare').append(table(['', ...ways.map((w, i) => ({ name: i === here ? `${w}, this one` : h('a', { href: D.others[i].page }, w), num: true, here: i === here }))], [
    ['Model and effort', ...ways.map(() => D.setup.same)],
    ['AI, at list price', ...bars(total('dollars'), dollars)],
    ['From the requests to the finished versions', ...bars(total('whole_minutes'), hours)],
    ['Weak spots left, in points', ...bars(total('weighted'), count)],
    ['Weak spots left, counted', ...total('causes').map(count)],
    ['Clean code, 1 to 5', ...total('clean').map(x => (x / steps.length).toFixed(2))],
    ['The code on GitHub', ...D.others.map(o => h('a', { href: o.repo }, o.repo.split('/').at(-1)))],
  ], 'four'));
}

// ---------------------------------------------------------------- the diagram

const KEY = [['person', 'Orange: the person, played by an AI'], ['coder', 'Blue: the coding agent'], ['other', "Purple: another agent, which doesn't write the code"], ['auto', 'Gray: automatic']];
const SPACING = '---\nconfig:\n  flowchart:\n    rankSpacing: 26\n    nodeSpacing: 22\n    padding: 8\n---\n';

const drawn = nodes => `flowchart TB\n${Object.values(nodes).join('\n')}\n${D.diagram.edges}`;
const DIAGRAMS = { method: { ...D.diagram, narrow: drawn, wide: drawn } };

const players = new Map();
class Player {
  constructor(name, figure) {
    Object.assign(this, { name, figure, def: DIAGRAMS[name], i: 0, timer: 0, touched: false });
    const button = (label, action, cls) => h('button', { type: 'button', class: cls, onclick: () => run(action, null, { root: document, doc: document, toast: m => console.warn(m) }) }, label);
    this.back = button('Back', `action:step?diagram=${name}&by=-1`);
    this.toggle = button('Play', `action:play?diagram=${name}`, 'main');
    this.next = button('Next', `action:step?diagram=${name}&by=1`);
    this.where = h('span', { class: 'where' });
    this.caption = h('p', { class: 'caption', 'aria-live': 'polite' });
    this.canvas = h('div', { class: 'canvas', hidden: true });
    this.items = this.def.steps.map((s, i) => h('li', {}, h('b', {}, `${this.def.nodes[s.at].slice(1).join(', ')}. `), ...this.mark(s), s.text));
    this.text = h('details', { class: 'more', open: true }, h('summary', {}, 'All steps as text'), h('ol', {}, this.items));
    this.state = h('p', { class: 'loading' }, 'The diagram is loading. The steps are below as text.');
    const roles = new Set(Object.values(this.def.nodes).map(n => n[0]));
    figure.append(this.state, this.canvas,
      h('ul', { class: 'key', 'aria-label': 'What the colors mean' }, KEY.filter(([r]) => roles.has(r)).map(([r, t]) => h('li', { class: `role-${r}` }, h('span', { class: 'swatch', 'aria-hidden': 'true' }), (r === 'auto' && this.def.gray) || t))),
      h('div', { class: 'player' }, h('div', { class: 'buttons', role: 'group', 'aria-label': 'Steps of this diagram' }, this.back, this.toggle, this.next, this.where), this.caption),
      this.text);
    this.go(0);
  }

  mark(s) { return s.red?.includes(s.at) && s.red.length ? ['Red. '] : s.green?.includes(s.at) ? ['Green. '] : []; }

  source(wide) {
    const nodes = Object.fromEntries(Object.entries(this.def.nodes).map(([id, [, a, b]]) => [id, `${id}["${a}<br/>${b}"]`]));
    const classes = Object.entries(this.def.nodes).map(([id, [role]]) => `  class ${id} role-${role}`);
    // Exactly one space between the parts of a click line, or Pele refuses the diagram.
    const clicks = Object.keys(this.def.nodes).map(id => {
      const to = this.def.steps.findIndex(s => s.at === id) + 1;
      return `  click ${id} href "action:step?diagram=${this.name}&to=${to}" "Go to step ${to}"`;
    });
    return `${SPACING}${this.def[wide ? 'wide' : 'narrow'](nodes)}\n${[...classes, ...clicks].join('\n')}\n`;
  }

  /** Draws the diagram, and draws it again when the place for it gets much wider or narrower. */
  draw(pele) {
    this.canvas.hidden = false;
    const width = () => this.canvas.clientWidth || this.figure.clientWidth;
    let wide = width() >= 860, failed = null;
    const options = { linkSchemes: ['https', 'action'], zoom: false, autoDirection: false, idPrefix: this.name, onRender: () => this.paint(), onError: e => { failed = e; } };
    const drawn = pele.mount(this.canvas, this.source(wide), options);
    if (failed || !this.canvas.querySelector('svg')) { drawn.destroy(); throw failed ?? new Error('no picture'); }
    new ResizeObserver(() => {
      if ((width() >= 860) === wide) return;
      wide = !wide;
      drawn.update(this.source(wide), options);
    }).observe(this.figure);
    this.state.remove();
    this.text.open = false;
    this.paint();
    this.watch();
  }

  fail() {
    this.canvas.remove();
    this.state.textContent = "The diagram couldn't be loaded. Here are its steps as text. The buttons still work.";
  }

  /** Plays once by itself when the reader gets there, unless the system asks for less motion. */
  watch() {
    new IntersectionObserver((seen, me) => {
      if (this.touched) return me.disconnect();
      if (seen.at(-1).isIntersecting) { if (!calm.matches) { me.disconnect(); this.play(); } }
    }, { threshold: 0.6 }).observe(this.canvas);
  }

  go(i) {
    this.i = Math.min(Math.max(i, 0), this.def.steps.length - 1);
    const s = this.def.steps[this.i];
    this.back.setAttribute('aria-disabled', this.i === 0);
    this.next.setAttribute('aria-disabled', this.i === this.def.steps.length - 1);
    this.where.textContent = `Step ${this.i + 1} of ${this.def.steps.length}`;
    this.caption.replaceChildren(...this.mark(s).map(t => h('strong', { class: t.startsWith('Red') ? 'bad' : 'good' }, t)), s.text);
    this.items.forEach((li, n) => { if (n === this.i) li.setAttribute('aria-current', 'step'); else li.removeAttribute('aria-current'); });
    this.paint();
  }

  paint() {
    const svg = this.canvas.querySelector('svg');
    if (!svg) return;
    const past = this.def.steps.slice(0, this.i + 1), now = past.at(-1);
    svg.setAttribute('aria-label', `${this.figure.getAttribute('aria-label')}. All steps are also below as text.`);
    const lit = new Set(past.map(s => s.at)), via = new Set(past.flatMap(s => s.via ?? [])), signs = new Map();
    for (const s of past) { for (const id of s.red ?? []) signs.set(id, 'red'); for (const id of s.green ?? []) signs.set(id, 'green'); }
    for (const g of svg.querySelectorAll('.pele-node[data-id]')) {
      const id = g.getAttribute('data-id');
      g.classList.toggle('is-lit', lit.has(id));
      g.classList.toggle('is-now', now.at === id);
      if (now.at === id) g.setAttribute('aria-current', 'step'); else g.removeAttribute('aria-current');
      this.sign(g, signs.get(id));
    }
    for (const g of svg.querySelectorAll('.pele-edge[data-id]')) {
      const [, from, to] = g.getAttribute('data-id').split('_');
      g.classList.toggle('is-lit', via.has(`${from}>${to}`));
      g.classList.toggle('is-now', Boolean(now.via?.includes(`${from}>${to}`)));
    }
  }

  /** The words "red" and "green" on the corner of a node, so that the color isn't the only sign. */
  sign(g, what) {
    const old = g.querySelector('.sign');
    if (old?.dataset.sign === what) return;
    old?.remove();
    const box = g.querySelector('rect');
    if (!what || !box) return;
    const s = (tag, attrs, text) => { const el = document.createElementNS('http://www.w3.org/2000/svg', tag); for (const k in attrs) el.setAttribute(k, attrs[k]); if (text) el.textContent = text; return el; };
    const x = Number(box.getAttribute('x')) + Number(box.getAttribute('width')), y = Number(box.getAttribute('y'));
    const sign = s('g', { class: `sign ${what}`, 'data-sign': what, transform: `translate(${x - 26},${y})` });
    sign.append(s('rect', { x: -28, y: -10, width: 56, height: 20, rx: 10 }), s('text', { x: 0, y: 4.5, 'text-anchor': 'middle', 'font-size': 13 }, what === 'red' ? '✗ red' : '✓ green'));
    g.append(sign);
  }

  play() {
    if (this.i === this.def.steps.length - 1) this.go(0);
    this.caption.setAttribute('aria-live', 'off');   // a screen reader shouldn't be interrupted by every step
    this.toggle.textContent = 'Pause';
    const wait = () => 2200 + 260 * this.def.steps[this.i].text.split(' ').length;
    const tick = () => {
      this.go(this.i + 1);
      if (this.i === this.def.steps.length - 1) return this.pause();
      this.timer = setTimeout(tick, wait());
    };
    clearTimeout(this.timer);
    this.timer = setTimeout(tick, wait());
  }

  pause() {
    clearTimeout(this.timer);
    this.timer = 0;
    this.caption.setAttribute('aria-live', 'polite');
    this.toggle.textContent = this.i === this.def.steps.length - 1 ? 'Play again' : 'Play';
  }
}

// Two actions for the diagrams, in the vocabulary of mermaid-actions. The buttons under a diagram use the same two.
register('play', p => {                                       // action:play?diagram=method          plays or pauses
  const d = players.get(p.get('diagram'));
  if (!d) return;
  d.touched = true;
  if (d.timer) d.pause(); else d.play();
});
register('step', p => {                                       // action:step?diagram=method&to=3     or &by=1, &by=-1
  const d = players.get(p.get('diagram'));
  if (!d) return;
  d.touched = true;
  const to = p.has('to') ? Number(p.get('to')) - 1 : d.i + Number(p.get('by') ?? 1);
  if (!Number.isInteger(to)) return;
  d.pause();
  d.go(to);
  d.pause();                                                  // the last step changes the name of the button
});

async function diagrams() {
  for (const figure of document.querySelectorAll('[data-diagram]')) players.set(figure.dataset.diagram, new Player(figure.dataset.diagram, figure));
  mountActions(document, { toast: m => console.warn(m) });
  let pele;
  try {
    const slow = new Promise((_, no) => setTimeout(() => no(new Error('too slow')), 15000));
    const [core, flowchart] = await Promise.race([Promise.all([import(`${RENDERER}core.js`), import(`${RENDERER}diagrams/flowchart.js`)]), slow]);
    core.register(flowchart.default);
    pele = core;
  } catch { /* no network, or the host is blocked: the steps stay as text */ }
  for (const p of players.values()) {
    try { if (pele) p.draw(pele); else p.fail(); } catch (e) { console.warn(e); p.fail(); }
  }
}
// ---------------------------------------------------------------- start

const theme = $('theme');
theme.value = document.documentElement.dataset.theme ?? 'system';
theme.onchange = () => {
  if (theme.value === 'system') delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = theme.value;
  try { localStorage.setItem('theme', theme.value); } catch { /* the choice lasts until the page is closed */ }
};
timeline();
setup();
weak();
costs();
diagrams();
document.documentElement.dataset.ready = 'yes';
