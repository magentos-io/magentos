'use strict';

// The architecture explorer's renderer. It knows nothing about crates,
// services, or events: it draws the `nodes` of a view in the `groups` of that
// view, with the `edges` between them, from the model `cargo xtask docs`
// extracts. A new kind of view needs no change here.
//
// Everything from the model reaches the page through textContent, never as
// markup, so a note in annotations.toml cannot inject anything.

(() => {
  const SVG = 'http://www.w3.org/2000/svg';
  const SUPPORTED_VERSION = 1;
  const POLL_MS = 2000;
  // A list longer than this is folded in the panel.
  const COLLAPSE_AFTER = 8;
  // How long "updated" stays in the status line before it says "live" again.
  const UPDATED_SHOWN_MS = 6000;

  const state = {
    model: null,
    index: null,
    viewId: null,
    selected: null, // a node id, or `group:<id>` for a lane
    query: '',
    hiddenKinds: new Set(),
    inline: false,
    updatedAt: 0,
    drawn: { nodes: new Map(), edges: [], cards: new Map() },
  };

  const $ = (id) => document.getElementById(id);

  // ---- DOM helpers

  function make(ns, tag, attrs, kids) {
    const node = ns ? document.createElementNS(ns, tag) : document.createElement(tag);
    for (const [key, value] of Object.entries(attrs || {})) {
      if (value === null || value === undefined || value === false) continue;
      if (key === 'on') {
        for (const [name, handler] of Object.entries(value)) node.addEventListener(name, handler);
      } else {
        node.setAttribute(key, value === true ? '' : String(value));
      }
    }
    for (const kid of kids.flat()) {
      if (kid === null || kid === undefined || kid === false) continue;
      node.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
    }
    return node;
  }
  const h = (tag, attrs, ...kids) => make(null, tag, attrs, kids);
  const s = (tag, attrs, ...kids) => make(SVG, tag, attrs, kids);

  const css = (value) => String(value).replace(/[^a-z0-9_-]/gi, '-');

  // ---- model

  function indexModel(model) {
    const nodes = new Map(model.nodes.map((node) => [node.id, node]));
    const out = new Map();
    const into = new Map();
    for (const edge of model.edges) {
      if (!out.has(edge.from)) out.set(edge.from, []);
      if (!into.has(edge.to)) into.set(edge.to, []);
      out.get(edge.from).push(edge);
      into.get(edge.to).push(edge);
    }
    return { nodes, out, into };
  }

  const currentView = () => state.model.views.find((view) => view.id === state.viewId);
  const nodesOf = (view) => state.model.nodes.filter((node) => node.view === view.id);
  const edgesOf = (view) => state.model.edges.filter((edge) => edge.view === view.id);
  const groupLabel = (view, id) => (view.groups.find((group) => group.id === id) || { label: id }).label;

  function load(model) {
    if (model.version > SUPPORTED_VERSION) {
      $('canvas').replaceChildren(
        h('p', { class: 'error' }, `This explorer reads model version ${SUPPORTED_VERSION}; the model is version ${model.version}. Reload the page, or update the viewer.`),
      );
      return;
    }
    state.model = model;
    state.index = indexModel(model);
    const wanted = readHash();
    if (!model.views.some((view) => view.id === state.viewId)) {
      state.viewId = wanted.view && model.views.some((view) => view.id === wanted.view) ? wanted.view : (model.views[0] || {}).id;
    }
    if (state.selected === null && wanted.node) state.selected = wanted.node;
    if (state.selected && !isGroupSelection(state.selected) && !state.index.nodes.has(state.selected)) state.selected = null;
    renderAll();
  }

  // ---- location

  function readHash() {
    const params = new URLSearchParams(location.hash.slice(1));
    return { view: params.get('view'), node: params.get('node') };
  }

  function writeHash() {
    const params = new URLSearchParams();
    if (state.viewId) params.set('view', state.viewId);
    if (state.selected) params.set('node', state.selected);
    history.replaceState(null, '', `#${params}`);
  }

  // ---- selection

  const isGroupSelection = (id) => typeof id === 'string' && id.startsWith('group:');

  function select(id) {
    if (id && !isGroupSelection(id)) {
      const node = state.index.nodes.get(id);
      if (!node) return;
      if (node.view !== state.viewId) {
        state.viewId = node.view;
        state.selected = id;
        writeHash();
        renderAll();
        reveal(id);
        return;
      }
    }
    state.selected = id;
    writeHash();
    applyHighlight();
    renderPanel();
    reveal(id);
  }

  function reveal(id) {
    const card = state.drawn.cards.get(id);
    if (card) card.scrollIntoView({ block: 'nearest' });
  }

  // ---- rendering

  function renderAll() {
    renderTabs();
    renderSummary();
    renderLegend();
    renderCanvas();
    renderRules();
    renderWarnings();
    renderPanel();
    writeHash();
  }

  function renderTabs() {
    $('tabs').replaceChildren(
      ...state.model.views.map((view) =>
        h('button', {
          type: 'button',
          role: 'tab',
          'aria-selected': String(view.id === state.viewId),
          on: {
            click: () => {
              state.viewId = view.id;
              state.selected = null;
              renderAll();
            },
          },
        }, view.title),
      ),
    );
  }

  function renderSummary() {
    const view = currentView();
    if (!view) return;
    const nodes = nodesOf(view).length;
    const edges = edgesOf(view).length;
    const counts = view.layout === 'list' ? `${nodes} entries` : `${nodes} nodes, ${edges} edges`;
    $('summary').textContent = `${view.summary} (${counts})`;
  }

  function renderLegend() {
    const view = currentView();
    const legend = $('legend');
    if (!view) return legend.replaceChildren();
    const kinds = [...new Set(edgesOf(view).map((edge) => edge.kind))].sort();
    const chips = kinds.map((kind) =>
      h('button', {
        type: 'button',
        class: 'chip',
        'aria-pressed': String(!state.hiddenKinds.has(kind)),
        title: `Show or hide ${kind} edges`,
        on: {
          click: () => {
            if (state.hiddenKinds.has(kind)) state.hiddenKinds.delete(kind);
            else state.hiddenKinds.add(kind);
            renderLegend();
            applyHighlight();
          },
        },
      }, h('span', { class: `swatch k-${css(kind)}` }), kind),
    );
    const extras = [];
    if (view.layout === 'lanes') {
      const base = state.inline ? '' : '/graph/';
      extras.push(
        h('span', { class: 'export' }, 'Export: ',
          h('a', { href: `${base}${view.id}.mmd`, target: '_blank', rel: 'noopener' }, 'Mermaid'), ' · ',
          h('a', { href: `${base}${view.id}.dot`, target: '_blank', rel: 'noopener' }, 'Graphviz')),
      );
    }
    legend.replaceChildren(...chips, ...extras);
  }

  function renderCanvas() {
    const view = currentView();
    state.drawn = { nodes: new Map(), edges: [], cards: new Map() };
    if (!view) return $('canvas').replaceChildren();
    $('canvas').replaceChildren(view.layout === 'list' ? drawList(view) : drawLanes(view));
    applyHighlight();
  }

  // Lanes: one band per group, boxes left to right and wrapped, edges between them.

  const GUTTER = 170;
  const PAD = 14;
  const ROW = 44;
  const BOX_HEIGHT = 28;
  const BOX_GAP = 10;
  const LANE_GAP = 10;

  const CHAR_WIDTH = 7.4;
  const BOX_MIN = 72;
  const BOX_MAX = 300;
  const boxWidth = (node) => Math.ceil(Math.min(BOX_MAX, Math.max(BOX_MIN, node.label.length * CHAR_WIDTH + 24)));
  // Only a label longer than the widest box is cut; a narrower one always fits.
  const fitLabel = (label) => {
    const room = Math.floor((BOX_MAX - 24) / CHAR_WIDTH);
    return label.length > room ? `${label.slice(0, room - 1)}…` : label;
  };

  function layoutLanes(view, nodes, width) {
    const members = new Map(view.groups.map((group) => [group.id, []]));
    for (const node of nodes) {
      if (!members.has(node.group)) members.set(node.group, []);
      members.get(node.group).push(node);
    }
    const lanes = [];
    const positions = new Map();
    let top = 0;
    let index = 0;
    for (const [id, list] of members) {
      if (list.length === 0) continue;
      const group = view.groups.find((g) => g.id === id) || { id, label: id };
      let x = GUTTER + PAD;
      let row = 0;
      for (const node of list) {
        const w = boxWidth(node);
        if (x + w > width - PAD && x > GUTTER + PAD) {
          x = GUTTER + PAD;
          row += 1;
        }
        positions.set(node.id, { x, y: top + PAD + row * ROW, w, h: BOX_HEIGHT, lane: index });
        x += w + BOX_GAP;
      }
      const height = PAD * 2 + row * ROW + BOX_HEIGHT;
      lanes.push({ group, index, top, height });
      top += height + LANE_GAP;
      index += 1;
    }
    return { lanes, positions, height: Math.max(top - LANE_GAP, 0) };
  }

  function edgePath(a, b) {
    const sameRow = Math.abs(a.y - b.y) < 2;
    if (sameRow) {
      const left = a.x < b.x ? a : b;
      const right = left === a ? b : a;
      const x1 = left.x + left.w;
      const x2 = right.x;
      const y = a.y + a.h / 2;
      const lift = 26;
      return left === a
        ? `M${x1},${y} C${x1 + 20},${y - lift} ${x2 - 20},${y - lift} ${x2},${y}`
        : `M${a.x},${y} C${a.x - 20},${y - lift} ${b.x + b.w + 20},${y - lift} ${b.x + b.w},${y}`;
    }
    const down = b.y > a.y;
    const x1 = a.x + a.w / 2;
    const x2 = b.x + b.w / 2;
    const y1 = down ? a.y + a.h : a.y;
    const y2 = down ? b.y : b.y + b.h;
    const bend = Math.max(24, Math.abs(y2 - y1) / 2);
    const sign = down ? 1 : -1;
    return `M${x1},${y1} C${x1},${y1 + sign * bend} ${x2},${y2 - sign * bend} ${x2},${y2}`;
  }

  function drawLanes(view) {
    const width = Math.max(760, $('canvas').clientWidth || 0);
    const nodes = nodesOf(view);
    const { lanes, positions, height } = layoutLanes(view, nodes, width);
    const svg = s('svg', { class: 'diagram', width, height: height + 4, viewBox: `0 0 ${width} ${height + 4}`, role: 'group', 'aria-label': view.title },
      s('defs', {}, s('marker', { id: 'arrow', viewBox: '0 0 10 10', refX: 9, refY: 5, markerWidth: 7, markerHeight: 7, orient: 'auto-start-reverse' }, s('path', { d: 'M0,0 L10,5 L0,10 z' }))),
    );

    for (const lane of lanes) {
      const group = lane.group;
      svg.append(
        s('g', { class: `lane-${lane.index % 8}` },
          s('rect', { class: 'lane-bg', x: 0, y: lane.top, width, height: lane.height, rx: 8 }),
          s('text', {
            class: 'lane-label', x: 12, y: lane.top + PAD + 17, tabindex: 0, role: 'button',
            on: { click: () => select(`group:${group.id}`), keydown: (event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); select(`group:${group.id}`); } } },
          }, group.label),
        ),
      );
    }

    const edgeLayer = s('g', {});
    svg.append(edgeLayer);
    for (const edge of edgesOf(view)) {
      const a = positions.get(edge.from);
      const b = positions.get(edge.to);
      if (!a || !b) continue; // the other end is in another view
      const path = s('path', { class: `edge k-${css(edge.kind)}`, d: edgePath(a, b) }, s('title', {}, `${edge.from} → ${edge.to}: ${edge.label || edge.kind}`));
      edgeLayer.append(path);
      state.drawn.edges.push({ edge, el: path });
    }

    for (const node of nodes) {
      const at = positions.get(node.id);
      const label = fitLabel(node.label);
      const group = s('g', {
        class: `node lane-${at.lane % 8}`, tabindex: 0, role: 'button', 'aria-label': `${node.label}, ${node.kind}`,
        on: { click: () => select(node.id), keydown: (event) => { if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); select(node.id); } } },
      },
      s('title', {}, node.label),
      s('rect', { x: at.x, y: at.y, width: at.w, height: at.h, rx: 6 }),
      s('text', { x: at.x + 12, y: at.y + 18 }, label));
      svg.append(group);
      state.drawn.nodes.set(node.id, group);
    }
    return svg;
  }

  // Lists: one section per group, one card per node, no edges.

  const verbClass = (verb) => `verb verb-${css(verb.toLowerCase())}`;

  function cardMeta(node) {
    if (node.kind === 'route') {
      const methods = Array.isArray(node.props.methods) ? node.props.methods : [];
      return h('span', { class: 'verbs' }, methods.map((m) => h('span', { class: verbClass(m.method) }, m.method)));
    }
    if (node.kind === 'operation') {
      return h('span', { class: 'card-meta' }, `${node.props.capability} · ${node.props.danger}`);
    }
    return node.summary ? h('span', { class: 'card-meta' }, node.summary) : null;
  }

  function drawList(view) {
    const root = h('div', { class: 'list' });
    const nodes = nodesOf(view);
    for (const group of view.groups) {
      const members = nodes.filter((node) => node.group === group.id);
      if (members.length === 0) continue;
      const cards = members.map((node) => {
        const card = h('button', { type: 'button', class: 'card', on: { click: () => select(node.id) } },
          h('span', { class: 'card-title' }, node.label.replace(/\//g, '/\u200b')), cardMeta(node));
        state.drawn.cards.set(node.id, card);
        return card;
      });
      root.append(h('section', { class: 'group' },
        h('h3', {}, group.label),
        group.summary ? h('p', { class: 'group-summary' }, group.summary) : null,
        h('div', { class: 'cards' }, cards)));
    }
    return root;
  }

  // ---- highlight, search, filters

  function matches(node) {
    const query = state.query.trim().toLowerCase();
    if (!query) return true;
    return [node.id, node.label, node.summary || '', node.kind].some((text) => text.toLowerCase().includes(query));
  }

  function applyHighlight() {
    const view = currentView();
    if (!view) return;
    const selected = state.selected && !isGroupSelection(state.selected) ? state.selected : null;
    const related = new Set();
    if (selected) {
      related.add(selected);
      for (const edge of state.index.out.get(selected) || []) related.add(edge.to);
      for (const edge of state.index.into.get(selected) || []) related.add(edge.from);
    }
    const searching = state.query.trim() !== '';

    for (const [id, el] of state.drawn.nodes) {
      const node = state.index.nodes.get(id);
      const dim = (selected && !related.has(id)) || (searching && !matches(node));
      el.classList.toggle('dim', Boolean(dim));
      el.classList.toggle('selected', id === selected);
    }
    for (const { edge, el } of state.drawn.edges) {
      const hidden = state.hiddenKinds.has(edge.kind);
      el.classList.toggle('off', hidden);
      const touches = selected && (edge.from === selected || edge.to === selected);
      el.classList.toggle('hl', Boolean(touches));
      el.classList.toggle('dim', Boolean(selected && !touches));
    }
    for (const [id, card] of state.drawn.cards) {
      const node = state.index.nodes.get(id);
      card.hidden = searching && !matches(node);
      card.classList.toggle('selected', id === selected);
    }
  }

  // ---- panel

  function nodeButton(id) {
    const node = state.index.nodes.get(id);
    if (!node) return h('code', {}, id);
    const elsewhere = node.view !== state.viewId ? state.model.views.find((view) => view.id === node.view) : null;
    return h('span', {},
      h('button', { type: 'button', class: 'link', on: { click: () => select(id) }, title: id }, node.label),
      elsewhere ? h('span', { class: 'edge-label' }, ` · ${node.kind}, ${elsewhere.title} view`) : null);
  }

  function cell(value) {
    if (value === null || value === undefined) return '';
    if (typeof value === 'boolean') return value ? '✓' : '—';
    if (Array.isArray(value)) return value.map(String).join(', ');
    if (typeof value === 'object') return JSON.stringify(value);
    return String(value).replace(/^io\.magentos\./, '');
  }

  // Rows with more than two fields do not fit a narrow panel as a table: each
  // becomes a block, its most telling field first and the rest beneath it.
  const PRIMARY_KEYS = ['type', 'method', 'name', 'id', 'label', 'path'];

  function stackedRows(rows, columns) {
    const primary = PRIMARY_KEYS.find((key) => columns.includes(key)) || columns[0];
    return h('div', { class: 'stack' }, rows.map((row) => h('div', { class: 'stack-row' },
      h('div', { class: 'stack-title' }, cell(row[primary])),
      ...columns.filter((key) => key !== primary && row[key] !== undefined && row[key] !== null).map((key) =>
        h('div', { class: 'stack-field' },
          h('span', { class: 'stack-key' }, `${key.replace(/_/g, ' ')} `),
          typeof row[key] === 'boolean' ? (row[key] ? '✓' : '—') : cell(row[key]))))));
  }

  function renderValue(value) {
    if (typeof value === 'boolean') return value ? 'yes' : 'no';
    if (value === null || value === undefined) return '';
    if (Array.isArray(value)) {
      if (value.length > 0 && value.every((item) => item && typeof item === 'object' && !Array.isArray(item))) {
        const columns = [...new Set(value.flatMap((row) => Object.keys(row)))];
        if (columns.length > 2) return stackedRows(value, columns);
        return h('table', { class: 'rows' },
          h('thead', {}, h('tr', {}, columns.map((column) => h('th', {}, column.replace(/_/g, ' '))))),
          h('tbody', {}, value.map((row) => h('tr', {}, columns.map((column) => h('td', {}, cell(row[column])))))));
      }
      const list = h('ul', { class: 'values' }, value.map((item) => h('li', {}, typeof item === 'object' ? JSON.stringify(item) : String(item))));
      return value.length > COLLAPSE_AFTER ? h('details', {}, h('summary', {}, `${value.length} names`), list) : list;
    }
    if (typeof value === 'object') return h('code', {}, JSON.stringify(value));
    return h('code', {}, String(value));
  }

  function relations(node) {
    const sections = [];
    const group = (edges, direction) => {
      const byKind = new Map();
      for (const edge of edges) {
        const key = edge.kind;
        if (!byKind.has(key)) byKind.set(key, []);
        byKind.get(key).push(edge);
      }
      for (const [kind, list] of [...byKind].sort((a, b) => a[0].localeCompare(b[0]))) {
        sections.push(
          h('h3', {}, direction === 'out' ? `${kind} →` : `← ${kind}`),
          h('ul', { class: 'relations' }, list.map((edge) => h('li', {},
            nodeButton(direction === 'out' ? edge.to : edge.from),
            edge.label ? h('span', { class: 'edge-label' }, ` ${edge.label}`) : null))),
        );
      }
    };
    group(state.index.out.get(node.id) || [], 'out');
    group(state.index.into.get(node.id) || [], 'in');
    return sections;
  }

  function renderPanel() {
    const panel = $('panel');
    const view = currentView();
    if (!view) return panel.replaceChildren();

    if (isGroupSelection(state.selected)) {
      const id = state.selected.slice('group:'.length);
      const group = view.groups.find((g) => g.id === id);
      const members = nodesOf(view).filter((node) => node.group === id);
      return panel.replaceChildren(
        h('h2', {}, group ? group.label : id),
        h('div', { class: 'badges' }, h('span', { class: 'badge' }, 'group'), h('span', { class: 'badge' }, `${members.length} nodes`)),
        group && group.summary ? h('p', {}, group.summary) : h('p', { class: 'hint' }, 'No note for this group.'),
        h('h3', {}, 'Members'),
        h('ul', { class: 'relations' }, members.map((node) => h('li', {}, nodeButton(node.id)))),
      );
    }

    const node = state.selected && state.index.nodes.get(state.selected);
    if (!node) {
      const counts = new Map();
      for (const item of nodesOf(view)) counts.set(item.kind, (counts.get(item.kind) || 0) + 1);
      return panel.replaceChildren(
        h('h2', {}, view.title),
        h('p', {}, view.summary),
        h('p', { class: 'hint' }, view.layout === 'list'
          ? 'Select a card to see its details. Search narrows the list.'
          : 'Select a box to see what it is, what it uses, and what uses it. Click a lane name for its note. Search dims what does not match.'),
        h('h3', {}, 'What is drawn'),
        h('ul', { class: 'values' }, [...counts].map(([kind, count]) => h('li', {}, `${count} ${kind}`))),
        h('p', { class: 'hint' }, 'Keys: / search · Esc clear'),
      );
    }

    const props = Object.entries(node.props || {});
    return panel.replaceChildren(
      h('h2', {}, node.label),
      h('div', { class: 'badges' },
        h('span', { class: 'badge' }, node.kind),
        h('span', { class: 'badge' }, groupLabel(view, node.group)),
        h('span', { class: 'badge mono' }, node.id)),
      node.summary ? h('p', {}, node.summary) : h('p', { class: 'hint' }, 'No note yet: add one to docs/architecture/annotations.toml.'),
      node.doc ? h('p', { class: 'doc' }, 'Read: ', h('code', {}, node.doc)) : null,
      props.length > 0 ? h('h3', {}, 'Facts from the code') : null,
      props.length > 0 ? h('dl', { class: 'props' }, props.flatMap(([key, value]) => [h('dt', {}, key.replace(/_/g, ' ')), h('dd', {}, renderValue(value))])) : null,
      ...relations(node),
    );
  }

  // ---- rules and warnings

  function renderRules() {
    const view = currentView();
    const rules = view ? state.model.rules.filter((rule) => rule.view === view.id) : [];
    const section = $('rules');
    section.hidden = rules.length === 0;
    if (rules.length === 0) return section.replaceChildren();
    section.replaceChildren(h('details', {},
      h('summary', {}, `Rules the code holds (${rules.length})`),
      h('ul', {}, rules.map((rule) => h('li', { title: rule.id }, rule.text)))));
  }

  function renderWarnings() {
    const warnings = state.model.warnings;
    const button = $('warnings');
    button.hidden = warnings.length === 0;
    button.textContent = `${warnings.length} warning${warnings.length === 1 ? '' : 's'}`;
    button.onclick = () => {
      const dialog = $('warning-dialog');
      const byKind = new Map();
      for (const warning of warnings) {
        if (!byKind.has(warning.kind)) byKind.set(warning.kind, []);
        byKind.get(warning.kind).push(warning);
      }
      dialog.replaceChildren(
        h('button', { type: 'button', class: 'close', on: { click: () => dialog.close() } }, 'Close'),
        h('h2', {}, 'What the explorer could not explain'),
        h('p', { class: 'hint' }, 'A note is missing or out of date, or an extractor failed. Nothing here fails a build.'),
        ...[...byKind].flatMap(([kind, list]) => [
          h('h3', {}, `${kind} (${list.length})`),
          h('ul', {}, list.map((warning) => h('li', {},
            state.index.nodes.has(warning.subject)
              ? h('button', { type: 'button', class: 'link', on: { click: () => { dialog.close(); select(warning.subject); } } }, warning.subject)
              : h('code', {}, warning.subject),
            ' ', warning.message))),
        ]),
      );
      dialog.showModal();
    };
  }

  function setStatus(text) {
    $('status').textContent = text;
  }

  // ---- loading and following

  async function fetchModel() {
    const response = await fetch('/api/model', { cache: 'no-store' });
    if (!response.ok) throw new Error(`the server answered ${response.status}`);
    return response.json();
  }

  async function poll() {
    try {
      const response = await fetch('/api/version', { cache: 'no-store' });
      const { fingerprint } = await response.json();
      if (fingerprint !== state.model.fingerprint) {
        load(await fetchModel());
        state.updatedAt = Date.now();
        setStatus(`updated · ${state.model.fingerprint.slice(0, 8)}`);
      } else if (Date.now() - state.updatedAt > UPDATED_SHOWN_MS) {
        setStatus(`live · ${fingerprint.slice(0, 8)}`);
      }
    } catch {
      setStatus('the server stopped; showing the last model');
    }
  }

  async function boot() {
    const inline = document.getElementById('model');
    if (inline) {
      state.inline = true;
      load(JSON.parse(inline.textContent));
      setStatus(`snapshot · ${state.model.fingerprint.slice(0, 8)}`);
      return;
    }
    try {
      load(await fetchModel());
      setStatus(`live · ${state.model.fingerprint.slice(0, 8)}`);
      setInterval(poll, POLL_MS);
    } catch (error) {
      $('canvas').replaceChildren(h('p', { class: 'error' }, `Cannot load the model: ${error.message}. Run cargo xtask docs serve, or open the file cargo xtask docs build wrote.`));
    }
  }

  $('search').addEventListener('input', (event) => {
    state.query = event.target.value;
    applyHighlight();
  });

  document.addEventListener('keydown', (event) => {
    const typing = event.target instanceof HTMLInputElement;
    if (event.key === '/' && !typing) {
      event.preventDefault();
      $('search').focus();
    } else if (event.key === 'Escape') {
      if (typing || state.query) {
        $('search').value = '';
        state.query = '';
        $('search').blur();
      }
      if (state.selected) {
        state.selected = null;
        writeHash();
        renderPanel();
      }
      applyHighlight();
    }
  });

  let resizeTimer = null;
  window.addEventListener('resize', () => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(() => {
      if (state.model && currentView() && currentView().layout === 'lanes') renderCanvas();
    }, 150);
  });

  window.addEventListener('hashchange', () => {
    if (!state.model) return;
    const wanted = readHash();
    if (wanted.view && wanted.view !== state.viewId && state.model.views.some((view) => view.id === wanted.view)) {
      state.viewId = wanted.view;
      state.selected = wanted.node || null;
      renderAll();
    } else if ((wanted.node || null) !== state.selected) {
      select(wanted.node || null);
    }
  });

  boot();
})();
