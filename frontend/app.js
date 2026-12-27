/* Codex Switcher v3 — Tauri v2 Native IPC + Streaming Precision Controller */

const tauriCore = window.__TAURI__?.core;
const tauriEvent = window.__TAURI__?.event;
const tauriWindow = window.__TAURI__?.window;

function invoke(cmd, args = {}) {
  if (!tauriCore?.invoke) {
    return Promise.reject(new Error("Tauri IPC 尚未初始化"));
  }
  return tauriCore.invoke(cmd, args);
}

const currentWin = tauriWindow?.getCurrentWindow?.();

/* Application State */
let appState = null;
let refreshingIds = new Set();
let refreshingAll = false;
let refreshProgress = null; // { done, total }
let editingAccountId = null;
let pendingDeleteAccount = null;

let activeFilter = "all"; // all | ready | limited | expiry
let searchQuery = "";
let sortBy = "smart"; // smart | primary | secondary | reset | subscription
let sortDir = "desc"; // desc | asc
let selectedAccountId = null;
let expandedAccountIds = new Set();
let visibleAccountsCache = [];
let reminderCount = 0;

let currentAuthUrl = "";
let currentVerifyUrl = "";
let currentDeviceCode = "";
let firstPaintRevealed = false;

/* DOM refs */
const el = {
  appShell: document.getElementById("appShell"),
  topbarDragSpacer: document.getElementById("topbarDragSpacer"),
  desktopStatusGroup: document.getElementById("desktopStatusGroup"),
  desktopDot: document.getElementById("desktopDot"),
  desktopIndicator: document.getElementById("desktopIndicator"),
  btnTopRestartDesktop: document.getElementById("btnTopRestartDesktop"),
  btnRefreshAll: document.getElementById("btnRefreshAll"),
  btnRefreshAllLabel: document.getElementById("btnRefreshAllLabel"),
  refreshStaleDot: document.getElementById("refreshStaleDot"),
  btnToggleMask: document.getElementById("btnToggleMask"),
  iconEyeOpen: document.getElementById("iconEyeOpen"),
  iconEyeOff: document.getElementById("iconEyeOff"),
  btnToggleTheme: document.getElementById("btnToggleTheme"),
  iconThemeSun: document.getElementById("iconThemeSun"),
  iconThemeMoon: document.getElementById("iconThemeMoon"),
  btnAddAccount: document.getElementById("btnAddAccount"),
  btnSwitchBest: document.getElementById("btnSwitchBest"),

  btnWinMinimize: document.getElementById("btnWinMinimize"),
  btnWinMaximize: document.getElementById("btnWinMaximize"),
  iconWinMax: document.getElementById("iconWinMax"),
  iconWinRestore: document.getElementById("iconWinRestore"),
  btnWinClose: document.getElementById("btnWinClose"),

  unsavedBanner: document.getElementById("unsavedBanner"),
  unsavedDesc: document.getElementById("unsavedDesc"),
  btnImportUnsaved: document.getElementById("btnImportUnsaved"),
  restartHintBanner: document.getElementById("restartHintBanner"),
  btnRestartDesktopNow: document.getElementById("btnRestartDesktopNow"),
  btnDismissRestartHint: document.getElementById("btnDismissRestartHint"),
  expiryNotice: document.getElementById("expiryNotice"),
  expirySummary: document.getElementById("expirySummary"),
  btnExpiryOnly: document.getElementById("btnExpiryOnly"),

  metricActive: document.getElementById("metricActive"),
  metricReady: document.getElementById("metricReady"),
  metricAvg5h: document.getElementById("metricAvg5h"),
  metricAvg7d: document.getElementById("metricAvg7d"),
  metricNextReset: document.getElementById("metricNextReset"),
  selectAutoRefresh: document.getElementById("selectAutoRefresh"),
  restartDesktopSwitchWrap: document.getElementById("restartDesktopSwitchWrap"),
  toggleRestartDesktop: document.getElementById("toggleRestartDesktop"),

  listToolbar: document.getElementById("listToolbar"),
  countAll: document.getElementById("countAll"),
  countReady: document.getElementById("countReady"),
  countLimited: document.getElementById("countLimited"),
  searchInput: document.getElementById("searchInput"),
  searchKbd: document.getElementById("searchKbd"),
  btnSearchClear: document.getElementById("btnSearchClear"),
  listConsole: document.getElementById("listConsole"),
  accountListBody: document.getElementById("accountListBody"),
  listNoMatch: document.getElementById("listNoMatch"),
  btnResetFilters: document.getElementById("btnResetFilters"),

  emptyState: document.getElementById("emptyState"),
  btnEmptyImport: document.getElementById("btnEmptyImport"),
  btnEmptyOAuth: document.getElementById("btnEmptyOAuth"),
  footerSecurity: document.getElementById("footerSecurity"),
  toggleMinimizeToTray: document.getElementById("toggleMinimizeToTray"),

  addModal: document.getElementById("addModal"),
  btnCloseAddModal: document.getElementById("btnCloseAddModal"),
  inputAlias: document.getElementById("inputAlias"),
  inputNotes: document.getElementById("inputNotes"),
  oauthIdleBox: document.getElementById("oauthIdleBox"),
  oauthPendingBox: document.getElementById("oauthPendingBox"),
  oauthStatusTitle: document.getElementById("oauthStatusTitle"),
  oauthUrlGroup: document.getElementById("oauthUrlGroup"),
  oauthUrlText: document.getElementById("oauthUrlText"),
  btnOpenAuthIncognito: document.getElementById("btnOpenAuthIncognito"),
  btnCopyAuthUrl: document.getElementById("btnCopyAuthUrl"),
  btnOpenAuthDefault: document.getElementById("btnOpenAuthDefault"),
  deviceCodeGroup: document.getElementById("deviceCodeGroup"),
  deviceUserCode: document.getElementById("deviceUserCode"),
  btnCopyDeviceCode: document.getElementById("btnCopyDeviceCode"),
  btnOpenDeviceIncognito: document.getElementById("btnOpenDeviceIncognito"),
  btnOpenDeviceDefault: document.getElementById("btnOpenDeviceDefault"),
  btnStartOAuth: document.getElementById("btnStartOAuth"),
  btnStartDeviceCode: document.getElementById("btnStartDeviceCode"),
  btnCancelOAuth: document.getElementById("btnCancelOAuth"),
  oauthErrorBox: document.getElementById("oauthErrorBox"),
  btnModalImportCurrent: document.getElementById("btnModalImportCurrent"),
  inputAuthPath: document.getElementById("inputAuthPath"),
  btnPickAuthFile: document.getElementById("btnPickAuthFile"),
  btnModalImportFile: document.getElementById("btnModalImportFile"),

  editModal: document.getElementById("editModal"),
  btnCloseEditModal: document.getElementById("btnCloseEditModal"),
  editAliasInput: document.getElementById("editAliasInput"),
  editNotesInput: document.getElementById("editNotesInput"),
  btnCancelEdit: document.getElementById("btnCancelEdit"),
  btnSaveEdit: document.getElementById("btnSaveEdit"),

  deleteModal: document.getElementById("deleteModal"),
  btnCloseDeleteModal: document.getElementById("btnCloseDeleteModal"),
  deleteModalCopy: document.getElementById("deleteModalCopy"),
  btnCancelDelete: document.getElementById("btnCancelDelete"),
  btnConfirmDelete: document.getElementById("btnConfirmDelete"),

  toastRegion: document.getElementById("toastRegion"),
};

function setHidden(node, hidden) {
  if (!node) return;
  node.toggleAttribute("hidden", Boolean(hidden));
}

/* Theme Management */
function applyTheme(theme) {
  const mode = theme === "light" ? "light" : "dark";
  document.documentElement.setAttribute("data-theme", mode);
  setHidden(el.iconThemeSun, mode === "light");
  setHidden(el.iconThemeMoon, mode === "dark");
}

function showToast(message, isError = false) {
  const node = document.createElement("div");
  node.className = "toast" + (isError ? " is-error" : "");
  node.textContent = message;
  el.toastRegion.appendChild(node);
  setTimeout(() => {
    node.remove();
  }, isError ? 4600 : 2800);
}

/* Formatting & Semantic Helpers */
const PLAN_LABELS = {
  plus: "Plus",
  pro: "Pro",
  prolite: "Pro Lite",
  promax: "Pro Max",
  team: "Team",
  business: "Business",
  enterprise: "Enterprise",
  free: "Free",
  go: "Go",
  edu: "Edu",
  edu_plus: "Edu Plus",
  edu_pro: "Edu Pro",
  apikey: "API Key",
  unknown: "ChatGPT",
};

const AVATAR_TONES = [
  { bg: "rgba(16, 185, 129, 0.13)", border: "rgba(52, 211, 153, 0.26)", fg: "#34d399", lightBg: "#e6f7f1", lightBorder: "#a7f3d0", lightFg: "#047857" },
  { bg: "rgba(56, 189, 248, 0.13)", border: "rgba(56, 189, 248, 0.26)", fg: "#38bdf8", lightBg: "#e8f4fd", lightBorder: "#bae6fd", lightFg: "#0369a1" },
  { bg: "rgba(148, 163, 184, 0.13)", border: "rgba(148, 163, 184, 0.24)", fg: "#cbd5e1", lightBg: "#f1f5f9", lightBorder: "#cbd5e1", lightFg: "#334155" },
  { bg: "rgba(251, 191, 36, 0.12)", border: "rgba(251, 191, 36, 0.25)", fg: "#fbbf24", lightBg: "#fef7e6", lightBorder: "#fde68a", lightFg: "#b45309" },
  { bg: "rgba(45, 212, 191, 0.13)", border: "rgba(45, 212, 191, 0.25)", fg: "#2dd4bf", lightBg: "#e6faf7", lightBorder: "#99f6e4", lightFg: "#0f766e" },
];

function hashCode(str) {
  let h = 0;
  for (let i = 0; i < str.length; i += 1) {
    h = (h * 31 + str.charCodeAt(i)) | 0;
  }
  return Math.abs(h);
}

function monogramText(alias) {
  const clean = (alias || "").trim();
  if (!clean) return "CX";
  if (/[\u4e00-\u9fff]/.test(clean[0])) {
    return clean.slice(0, 2);
  }
  const tokens = clean.split(/[\s._-]+/).filter(Boolean);
  if (tokens.length >= 2) {
    return (tokens[0][0] + tokens[1][0]).toUpperCase();
  }
  return clean.slice(0, 2).toUpperCase();
}

function buildAvatar(account) {
  const box = document.createElement("div");
  box.className = "row-avatar";
  const isLight = document.documentElement.getAttribute("data-theme") === "light";
  const tone = AVATAR_TONES[hashCode(account.id || account.alias || "a") % AVATAR_TONES.length];
  box.style.background = isLight ? tone.lightBg : tone.bg;
  box.style.borderColor = isLight ? tone.lightBorder : tone.border;
  box.style.color = isLight ? tone.lightFg : tone.fg;
  box.textContent = monogramText(account.alias);
  return box;
}

function formatPlan(plan) {
  const key = String(plan || "unknown").toLowerCase();
  return PLAN_LABELS[key] || plan || "ChatGPT";
}

function formatDurationCompact(sec) {
  if (sec <= 0) return "已到点";
  const d = Math.floor(sec / 86400);
  const h = Math.floor((sec % 86400) / 3600);
  const m = Math.floor((sec % 3600) / 60);
  const s = Math.floor(sec % 60);
  if (d > 0) return `${d}天${h}时`;
  if (h > 0) return `${h}时${m}分`;
  if (m > 0) return `${m}分${s}秒`;
  return `${s}秒`;
}

function formatClockCompact(unixTs) {
  const d = new Date(unixTs * 1000);
  const now = new Date();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameDay) return `${hh}:${mm}`;
  const tomorrow = new Date(now);
  tomorrow.setDate(now.getDate() + 1);
  const isTomorrow =
    d.getFullYear() === tomorrow.getFullYear() &&
    d.getMonth() === tomorrow.getMonth() &&
    d.getDate() === tomorrow.getDate();
  if (isTomorrow) return `明日 ${hh}:${mm}`;
  const mo = String(d.getMonth() + 1).padStart(2, "0");
  const da = String(d.getDate()).padStart(2, "0");
  return `${mo}/${da} ${hh}:${mm}`;
}

function formatResetInline(win, nowSec) {
  if (!win || !win.resets_at) return "未查询";
  const diff = win.resets_at - nowSec;
  if (diff <= 0) return "已到重置 · 需刷新";
  return `${formatDurationCompact(diff)} · ${formatClockCompact(win.resets_at)}`;
}

function formatRelativeFetch(ts, nowSec) {
  if (!ts) return "尚未查询";
  const diff = Math.max(0, Math.floor(nowSec - ts));
  if (diff < 10) return "刚刚";
  if (diff < 60) return `${diff}秒前`;
  if (diff < 3600) return `${Math.floor(diff / 60)}分钟前`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}小时前`;
  return formatClockCompact(ts);
}

function toneForRemaining(remainingPct) {
  if (typeof remainingPct !== "number") return "tone-neutral";
  if (remainingPct <= 15) return "tone-danger";
  if (remainingPct <= 40) return "tone-warn";
  return "tone-ready";
}

function isUsableStatus(status) {
  return status === "ready" || status === "low";
}

function statusMeta(account, isRecommended) {
  if (account.is_active) {
    if (account.status === "limited_5h") return { label: "激活 · 5h 已满", tone: "tone-danger" };
    if (account.status === "limited_7d") return { label: "激活 · 周额已满", tone: "tone-danger" };
    if (account.status === "limited") return { label: "激活 · 受限", tone: "tone-danger" };
    if (account.status === "auth_error") return { label: "激活 · 凭证失效", tone: "tone-danger" };
    if (account.status === "low") return { label: "激活 · 余量偏低", tone: "tone-warn" };
    return { label: "当前激活", tone: "tone-active" };
  }
  switch (account.status) {
    case "ready":
      return { label: isRecommended ? "最佳余量" : "随时可切", tone: "tone-ready" };
    case "low":
      return { label: "余量偏低", tone: "tone-warn" };
    case "limited_5h":
      return { label: "5 小时冷却", tone: "tone-danger" };
    case "limited_7d":
      return { label: "周额度冷却", tone: "tone-danger" };
    case "limited":
      return { label: "额度受限", tone: "tone-danger" };
    case "reset_due":
      return { label: "已到重置点", tone: "tone-warn" };
    case "auth_error":
      return { label: "凭证失效", tone: "tone-danger" };
    case "error":
      return { label: "查询异常", tone: "tone-danger" };
    default:
      return { label: "未查询", tone: "tone-neutral" };
  }
}

function svgIcon(paths, size = 14) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  for (const d of Array.isArray(paths) ? paths : [paths]) {
    const p = document.createElementNS(ns, "path");
    p.setAttribute("d", d);
    p.setAttribute("stroke", "currentColor");
    p.setAttribute("stroke-width", "1.9");
    p.setAttribute("stroke-linecap", "round");
    p.setAttribute("stroke-linejoin", "round");
    svg.appendChild(p);
  }
  return svg;
}

function hasExtraDetails(account) {
  const q = account.quota;
  if (!q) return false;
  const hasBuckets = Array.isArray(q.extra_buckets) && q.extra_buckets.length > 0;
  const hasCredits = Boolean(q.credits && (q.credits.has_credits || q.credits.unlimited));
  const hasVouchers = Boolean(q.reset_credits && q.reset_credits.available_count > 0);
  return hasBuckets || hasCredits || hasVouchers;
}

/* Sorting & Filtering */
function smartScore(acc, recommendedId) {
  if (acc.is_active) return 1_000_000;
  if (acc.id === recommendedId) return 900_000;
  const p = acc.quota?.primary?.remaining_percent;
  const s = acc.quota?.secondary?.remaining_percent;
  const pv = typeof p === "number" ? p : -1;
  const sv = typeof s === "number" ? s : -1;
  const usable = isUsableStatus(acc.status) ? 500_000 : 0;
  const bottleneck = pv >= 0 && sv >= 0 ? Math.min(pv, sv) : Math.max(pv, sv);
  return usable + bottleneck * 1000 + pv * 10 + sv;
}

function getFilteredSortedAccounts(accounts, recommendedId, nowSec) {
  const q = searchQuery.trim().toLowerCase();
  const filtered = accounts.filter((acc) => {
    if (activeFilter === "ready" && !isUsableStatus(acc.status)) return false;
    if (activeFilter === "limited" && isUsableStatus(acc.status)) return false;
    if (activeFilter === "expiry" && !needsReminder(acc, nowSec)) return false;
    if (q) {
      const hay = `${acc.alias || ""} ${acc.email || ""} ${acc.notes || ""} ${acc.plan_type || ""}`.toLowerCase();
      if (!hay.includes(q)) return false;
    }
    return true;
  });

  const dir = sortDir === "asc" ? 1 : -1;
  return filtered.sort((a, b) => {
    if (sortBy === "smart") {
      return smartScore(b, recommendedId) - smartScore(a, recommendedId);
    }
    if (sortBy === "primary") {
      const pa = a.quota?.primary?.remaining_percent ?? -1;
      const pb = b.quota?.primary?.remaining_percent ?? -1;
      if (pa !== pb) return (pa - pb) * dir;
      return ((a.quota?.secondary?.remaining_percent ?? -1) - (b.quota?.secondary?.remaining_percent ?? -1)) * dir;
    }
    if (sortBy === "secondary") {
      const sa = a.quota?.secondary?.remaining_percent ?? -1;
      const sb = b.quota?.secondary?.remaining_percent ?? -1;
      if (sa !== sb) return (sa - sb) * dir;
      return ((a.quota?.primary?.remaining_percent ?? -1) - (b.quota?.primary?.remaining_percent ?? -1)) * dir;
    }
    if (sortBy === "subscription") {
      const left = a.subscription?.until;
      const right = b.subscription?.until;
      if (!left || !right) return Number(!left) - Number(!right);
      return (left - right) * dir;
    }
    if (sortBy === "reset") {
      const ra = a.quota?.primary?.resets_at ?? Number.MAX_SAFE_INTEGER;
      const rb = b.quota?.primary?.resets_at ?? Number.MAX_SAFE_INTEGER;
      return (ra - rb) * dir;
    }
    return (a.alias || "").localeCompare(b.alias || "", "zh-CN") * dir;
  });
}

const DAY = 86400;

function needsReminder(account, nowSec) {
  const end = account.subscription?.until;
  return end && end - nowSec <= 7 * DAY;
}

function localDateTime(ts) {
  if (!ts) return "未提供";
  const d = new Date(ts * 1000);
  const pad = (v) => String(v).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function subscriptionLeft(seconds) {
  if (seconds <= 0) return "本期已结束";
  if (seconds < 3600) return `剩 ${Math.ceil(seconds / 60)} 分钟`;
  if (seconds < DAY) return `剩 ${Math.ceil(seconds / 3600)} 小时`;
  return `剩 ${Math.ceil(seconds / DAY)} 天`;
}

function updateRemaining(badge, nowSec) {
  const seconds = Number(badge.dataset.until) - nowSec;
  const label = subscriptionLeft(seconds);
  if (badge.textContent === label) return;
  badge.textContent = label;
  badge.classList.toggle("tone-warn", seconds > 3 * DAY && seconds <= 7 * DAY);
  badge.classList.toggle("tone-danger", seconds <= 3 * DAY);
}

function buildSubscriptionCell(period, nowSec) {
  const {start, until, checked_at} = period || {};
  const cell = document.createElement("div");
  cell.className = "cell-subscription tabular";
  if (!start && !until) {
    cell.textContent = "未提供";
    cell.title = "当前凭证中没有订阅起止时间";
    return cell;
  }
  const dates = document.createElement("div");
  dates.className = "subscription-dates";
  dates.textContent = `起  ${localDateTime(start)}\n止  ${localDateTime(until)}`;
  const badge = document.createElement("span");
  badge.className = "subscription-left";
  if (until) {
    badge.dataset.until = until;
    updateRemaining(badge, nowSec);
  } else {
    badge.textContent = "未知";
  }
  cell.title = `凭证记录的订阅周期（本机时间）\n${dates.textContent}`
    + (checked_at ? `\n上次核对  ${localDateTime(checked_at)}` : "")
    + "\n续订后记录可能延迟更新，请以订阅页面为准。";
  cell.append(dates, badge);
  return cell;
}

function updateExpiryNotice(accounts, nowSec) {
  let soon = 0, ended = 0, nearest = Infinity;
  for (const account of accounts) {
    if (!needsReminder(account, nowSec)) continue;
    const left = account.subscription.until - nowSec;
    if (left <= 0) ended++;
    else {
      soon++;
      nearest = Math.min(nearest, left);
    }
  }
  const count = soon + ended;
  if (!count) {
    if (!el.expiryNotice.hidden) el.expiryNotice.hidden = true;
    if (activeFilter === "expiry") activeFilter = "all";
    return 0;
  }
  if (el.expiryNotice.hidden) el.expiryNotice.hidden = false;
  const parts = [];
  if (soon) parts.push(`${soon} 个账号将在 7 天内到期，${soon > 1 ? "最早到期的" : ""}还${subscriptionLeft(nearest)}`);
  if (ended) parts.push(`${ended} 个账号已到本期结束时间，请核对续订情况`);
  const summary = parts.join("  ·  ");
  if (el.expirySummary.textContent !== summary) el.expirySummary.textContent = summary;
  el.expiryNotice.classList.toggle("is-urgent", nearest <= 3 * DAY);
  return count;
}

function buildQuotaCell(win, nowSec) {
  const cell = document.createElement("div");
  cell.className = "cell-quota";

  const pct = typeof win?.remaining_percent === "number" ? Math.max(0, Math.min(100, win.remaining_percent)) : null;
  const tone = toneForRemaining(pct);

  const head = document.createElement("div");
  head.className = "q-head tabular";

  const pctEl = document.createElement("span");
  pctEl.className = `q-pct ${tone}`;
  pctEl.textContent = pct !== null ? `${pct}%` : "--";

  const resetEl = document.createElement("span");
  resetEl.className = "q-reset";
  resetEl.dataset.resetTs = win?.resets_at ? String(win.resets_at) : "";
  resetEl.textContent = formatResetInline(win, nowSec);

  head.append(pctEl, resetEl);

  const track = document.createElement("div");
  track.className = "q-track";
  const fill = document.createElement("div");
  fill.className = `q-fill ${tone}`;
  fill.style.width = pct !== null ? `${pct}%` : "0%";
  track.appendChild(fill);

  cell.append(head, track);
  return cell;
}

function buildExtraDrawer(account) {
  const drawer = document.createElement("div");
  drawer.className = "row-drawer tabular";
  const q = account.quota || {};

  if (Array.isArray(q.extra_buckets)) {
    for (const b of q.extra_buckets) {
      const g = document.createElement("div");
      g.className = "drawer-group";
      const k = document.createElement("span");
      k.className = "drawer-k";
      k.textContent = `${b.label || b.limit_id}`;
      const p5 = typeof b.primary?.remaining_percent === "number" ? `5h ${b.primary.remaining_percent}%` : null;
      const p7 = typeof b.secondary?.remaining_percent === "number" ? `周 ${b.secondary.remaining_percent}%` : null;
      const v = document.createElement("span");
      v.className = "drawer-v";
      v.textContent = [p5, p7].filter(Boolean).join(" · ") || "可用";
      g.append(k, v);
      drawer.appendChild(g);
    }
  }

  if (q.credits && (q.credits.has_credits || q.credits.unlimited)) {
    const g = document.createElement("div");
    g.className = "drawer-group";
    const k = document.createElement("span");
    k.className = "drawer-k";
    k.textContent = "附加余额";
    const v = document.createElement("span");
    v.className = "drawer-v tone-ready";
    v.textContent = q.credits.unlimited ? "无限额度" : String(q.credits.balance ?? "已开通");
    g.append(k, v);
    drawer.appendChild(g);
  }

  if (q.reset_credits && q.reset_credits.available_count > 0) {
    const g = document.createElement("div");
    g.className = "drawer-group";
    const k = document.createElement("span");
    k.className = "drawer-k";
    k.textContent = "额度重置券";
    const v = document.createElement("span");
    v.className = "drawer-v tone-ready";
    v.textContent = `${q.reset_credits.available_count} 张可用`;
    g.append(k, v);
    drawer.appendChild(g);
  }

  return drawer;
}

function renderAccountItem(account, isRecommended, maskEmails, nowSec) {
  const wrap = document.createElement("div");
  wrap.className = "account-item";
  const expandable = hasExtraDetails(account);
  const isExpanded = expandable && expandedAccountIds.has(account.id);
  if (isExpanded) wrap.classList.add("is-expanded");

  const row = document.createElement("div");
  row.className = "account-row";
  row.setAttribute("role", "listitem");
  row.dataset.accountId = account.id;
  if (account.is_active) row.classList.add("is-active");
  if (isRecommended && !account.is_active) row.classList.add("is-recommended");
  if (account.id === selectedAccountId) row.classList.add("is-selected");

  row.addEventListener("click", (e) => {
    if (e.target.closest("button")) return;
    selectedAccountId = account.id;
    updateSelectionHighlight();
  });

  /* Col 1: Identity */
  const cellAcc = document.createElement("div");
  cellAcc.className = "cell-account";
  cellAcc.appendChild(buildAvatar(account));

  const identText = document.createElement("div");
  identText.className = "cell-ident-text";

  const identTop = document.createElement("div");
  identTop.className = "ident-top";

  const aliasEl = document.createElement("span");
  aliasEl.className = "row-alias";
  aliasEl.textContent = account.alias;
  aliasEl.title = "双击修改别名和备注";
  aliasEl.addEventListener("dblclick", (e) => {
    e.stopPropagation();
    openEditModal(account);
  });

  const planEl = document.createElement("span");
  planEl.className = "row-plan";
  planEl.textContent = formatPlan(account.plan_type);

  identTop.append(aliasEl, planEl);

  const resetCount = account.quota?.reset_credits?.available_count || 0;
  if (resetCount > 0) {
    const voucher = document.createElement("span");
    voucher.className = "row-voucher";
    voucher.textContent = `· 重置券×${resetCount}`;
    voucher.title = `含 ${resetCount} 次官方免费额度重置券`;
    identTop.appendChild(voucher);
  }

  if (expandable) {
    const cue = document.createElement("button");
    cue.type = "button";
    cue.className = "row-expand-cue";
    cue.title = isExpanded ? "收起扩展额度详情" : "展开扩展额度与余额详情";
    cue.appendChild(svgIcon("M6 9l6 6 6-6", 12));
    cue.addEventListener("click", (e) => {
      e.stopPropagation();
      if (expandedAccountIds.has(account.id)) {
        expandedAccountIds.delete(account.id);
      } else {
        expandedAccountIds.add(account.id);
      }
      renderState();
    });
    identTop.appendChild(cue);
  }

  const emailEl = document.createElement("div");
  emailEl.className = "row-email";
  const dispEmail = maskEmails ? account.masked_email : (account.email || "未读取到邮箱");
  emailEl.textContent = dispEmail;
  emailEl.title = account.email ? "点击复制完整邮箱" : "";
  if (account.email) {
    emailEl.addEventListener("click", async (e) => {
      e.stopPropagation();
      try {
        await invoke("copy_to_clipboard", { text: account.email });
        showToast(`已复制邮箱：${maskEmails ? account.masked_email : account.email}`);
      } catch {
        // ignore
      }
    });
  }

  identText.append(identTop, emailEl);

  if (account.notes) {
    const notesEl = document.createElement("div");
    notesEl.className = "row-notes";
    notesEl.textContent = account.notes;
    identText.appendChild(notesEl);
  }

  cellAcc.appendChild(identText);
  row.appendChild(cellAcc);

  /* Col 2 & 3: 5h & 7d Quota */
  const quota = account.quota;
  if (quota && !quota.ok) {
    const errCell = document.createElement("div");
    errCell.className = "cell-quota-error";
    errCell.textContent = quota.error || "查询额度失败";
    errCell.title = quota.error || "";
    row.appendChild(errCell);
  } else {
    row.appendChild(buildQuotaCell(quota?.primary || null, nowSec));
    row.appendChild(buildQuotaCell(quota?.secondary || null, nowSec));
  }

  row.appendChild(buildSubscriptionCell(account.subscription, nowSec));

  /* Col 5: Status & Freshness */
  const cellStatus = document.createElement("div");
  cellStatus.className = "cell-status";

  const st = statusMeta(account, isRecommended);
  const stLine = document.createElement("span");
  stLine.className = `status-line ${st.tone}`;
  const dot = document.createElement("span");
  dot.className = "status-dot";
  stLine.append(dot, document.createTextNode(st.label));

  const updLine = document.createElement("span");
  updLine.className = "updated-line tabular";
  updLine.dataset.fetchedAt = quota?.fetched_at ? String(quota.fetched_at) : "";
  updLine.textContent = formatRelativeFetch(quota?.fetched_at || null, nowSec);

  cellStatus.append(stLine, updLine);
  row.appendChild(cellStatus);

  /* Col 6: Actions */
  const cellAct = document.createElement("div");
  cellAct.className = "cell-actions";

  const tools = document.createElement("div");
  tools.className = "row-tools";

  const btnRef = document.createElement("button");
  btnRef.type = "button";
  btnRef.className = "icon-btn" + (refreshingIds.has(account.id) ? " is-spinning" : "");
  btnRef.title = "刷新该账号额度";
  btnRef.setAttribute("aria-label", `刷新 ${account.alias}`);
  btnRef.disabled = refreshingIds.has(account.id) || refreshingAll;
  btnRef.appendChild(svgIcon(["M21 12a9 9 0 1 1-2.64-6.36L21 8", "M21 3v5h-5"]));
  btnRef.addEventListener("click", () => handleRefreshOne(account.id));

  const btnEdit = document.createElement("button");
  btnEdit.type = "button";
  btnEdit.className = "icon-btn";
  btnEdit.title = "编辑别名或备注";
  btnEdit.setAttribute("aria-label", `编辑 ${account.alias}`);
  btnEdit.appendChild(svgIcon(["M12 20h9", "M16.5 3.5a2.12 2.12 0 1 1 3 3L7 19l-4 1 1-4 12.5-12.5z"]));
  btnEdit.addEventListener("click", () => openEditModal(account));

  const btnDel = document.createElement("button");
  btnDel.type = "button";
  btnDel.className = "icon-btn is-danger";
  btnDel.title = "从凭证库移除";
  btnDel.setAttribute("aria-label", `移除 ${account.alias}`);
  btnDel.appendChild(svgIcon(["M3 6h18", "M8 6V4h8v2", "M19 6l-1 14H6L5 6"]));
  btnDel.addEventListener("click", () => openDeleteModal(account));

  tools.append(btnRef, btnEdit, btnDel);
  cellAct.appendChild(tools);

  if (account.is_active) {
    const lbl = document.createElement("span");
    lbl.className = "active-state-label";
    lbl.append(svgIcon("M20 6L9 17l-5-5", 13), document.createTextNode("使用中"));
    cellAct.appendChild(lbl);
  } else {
    const swBtn = document.createElement("button");
    swBtn.type = "button";
    swBtn.className = isRecommended ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm";
    swBtn.textContent = "切换";
    swBtn.addEventListener("click", () => handleSwitchTo(account));
    cellAct.appendChild(swBtn);
  }

  row.appendChild(cellAct);
  wrap.appendChild(row);

  if (isExpanded) {
    wrap.appendChild(buildExtraDrawer(account));
  }

  return wrap;
}

function updateSelectionHighlight() {
  el.accountListBody.querySelectorAll(".account-row").forEach((node) => {
    node.classList.toggle("is-selected", node.dataset.accountId === selectedAccountId);
  });
}

function updateSortHeaders() {
  document.querySelectorAll(".col-sort").forEach((btn) => {
    const key = btn.dataset.sort;
    const isActive = key === sortBy;
    btn.classList.toggle("is-sorted", isActive);
    const ind = btn.querySelector(".sort-ind");
    if (ind) {
      if (!isActive) {
        ind.textContent = "";
      } else if (key === "smart") {
        ind.textContent = "· 智能";
      } else {
        ind.textContent = sortDir === "desc" ? "↓" : "↑";
      }
    }
  });
}

function renderState() {
  if (!appState) return;
  const nowSec = Math.floor(Date.now() / 1000);
  const accounts = appState.accounts || [];
  const settings = appState.settings || {};
  const desktop = appState.desktop || {};
  const maskEmails = Boolean(settings.mask_emails);

  applyTheme(settings.theme || "dark");

  /* Desktop status */
  if (desktop.running) {
    el.desktopStatusGroup.hidden = false;
    el.desktopDot.classList.add("is-running");
    el.desktopIndicator.textContent = "Codex 桌面端运行中";
    el.btnTopRestartDesktop.hidden = false;
  } else if (desktop.installed) {
    el.desktopStatusGroup.hidden = false;
    el.desktopDot.classList.remove("is-running");
    el.desktopIndicator.textContent = "Codex 桌面端未运行";
    el.btnTopRestartDesktop.hidden = true;
  } else {
    el.desktopStatusGroup.hidden = true;
  }

  if (desktop.installed) {
    el.restartDesktopSwitchWrap.hidden = false;
    el.toggleRestartDesktop.checked = Boolean(settings.restart_desktop_on_switch);
  } else {
    el.restartDesktopSwitchWrap.hidden = true;
  }

  /* Unsaved current auth banner */
  const live = appState.live_auth || {};
  if (live.present && live.unsaved) {
    const dispEmail = maskEmails ? live.masked_email : (live.email || "当前账号");
    el.unsavedDesc.textContent = `当前本机登录的是 ${dispEmail}（${formatPlan(live.plan_type)}），建议先导入凭证库以免切换时覆盖。`;
    el.unsavedBanner.hidden = false;
  } else {
    el.unsavedBanner.hidden = true;
  }

  /* Summary metrics */
  const activeAcc = accounts.find((a) => a.is_active) || null;
  const readyAccs = accounts.filter((a) => isUsableStatus(a.status));
  const limitedAccs = accounts.filter((a) => !isUsableStatus(a.status));

  el.metricActive.textContent = activeAcc
    ? `${activeAcc.alias}${typeof activeAcc.quota?.primary?.remaining_percent === "number" ? ` · ${activeAcc.quota.primary.remaining_percent}%` : ""}`
    : (live.present ? "未导入" : "未登录");
  el.metricReady.textContent = `${readyAccs.length} / ${accounts.length}`;

  const pVals = accounts.map((a) => a.quota?.primary?.remaining_percent).filter((v) => typeof v === "number");
  const sVals = accounts.map((a) => a.quota?.secondary?.remaining_percent).filter((v) => typeof v === "number");
  el.metricAvg5h.textContent = pVals.length ? `${Math.round(pVals.reduce((x, y) => x + y, 0) / pVals.length)}%` : "--";
  el.metricAvg7d.textContent = sVals.length ? `${Math.round(sVals.reduce((x, y) => x + y, 0) / sVals.length)}%` : "--";

  let earliestReset = null;
  let oldestFetch = null;
  for (const a of accounts) {
    const p = a.quota?.primary?.resets_at;
    if (p && p > nowSec && (earliestReset === null || p < earliestReset)) {
      earliestReset = p;
    }
    const f = a.quota?.fetched_at;
    if (f && (oldestFetch === null || f < oldestFetch)) {
      oldestFetch = f;
    }
  }
  el.metricNextReset.dataset.resetTs = earliestReset ? String(earliestReset) : "";
  el.metricNextReset.textContent = earliestReset ? formatDurationCompact(earliestReset - nowSec) : "暂无";

  const isStale = oldestFetch !== null && nowSec - oldestFetch > 900;
  el.refreshStaleDot.hidden = !(isStale && !refreshingAll);

  /* Controls */
  el.selectAutoRefresh.value = String(settings.auto_refresh_mins || 0);
  el.btnToggleMask.setAttribute("aria-pressed", String(maskEmails));
  el.btnToggleMask.title = maskEmails ? "点击显示完整邮箱" : "点击隐藏邮箱隐私";
  setHidden(el.iconEyeOpen, maskEmails);
  setHidden(el.iconEyeOff, !maskEmails);

  el.btnSwitchBest.disabled = !appState.recommended_id || (activeAcc && appState.recommended_id === activeAcc.id);
  el.btnRefreshAll.disabled = refreshingAll || accounts.length === 0;
  el.btnRefreshAll.classList.toggle("is-spinning", refreshingAll);
  if (refreshingAll && refreshProgress) {
    el.btnRefreshAllLabel.textContent = `刷新 ${refreshProgress.done}/${refreshProgress.total}`;
  } else if (refreshingAll) {
    el.btnRefreshAllLabel.textContent = "刷新中...";
  } else {
    el.btnRefreshAllLabel.textContent = "刷新额度";
  }

  el.searchKbd.hidden = searchQuery.length > 0;
  el.btnSearchClear.hidden = searchQuery.length === 0;

  /* Filter counts */
  reminderCount = updateExpiryNotice(accounts, nowSec);
  const only = activeFilter === "expiry";
  el.btnExpiryOnly.textContent = only ? "显示全部" : "只看提醒";
  el.btnExpiryOnly.setAttribute("aria-pressed", String(only));
  el.countAll.textContent = String(accounts.length);
  el.countReady.textContent = String(readyAccs.length);
  el.countLimited.textContent = String(limitedAccs.length);
  document.querySelectorAll(".filter-tab").forEach((tab) => {
    const act = tab.dataset.filter === activeFilter;
    tab.classList.toggle("is-active", act);
    tab.setAttribute("aria-selected", String(act));
  });

  updateSortHeaders();

  /* Render List */
  el.accountListBody.replaceChildren();
  if (accounts.length === 0) {
    el.listToolbar.hidden = true;
    el.listConsole.hidden = true;
    el.emptyState.hidden = false;
    visibleAccountsCache = [];
  } else {
    el.emptyState.hidden = true;
    el.listToolbar.hidden = false;
    el.listConsole.hidden = false;

    const rows = getFilteredSortedAccounts(accounts, appState.recommended_id, nowSec);
    visibleAccountsCache = rows;
    if (rows.length === 0) {
      el.listNoMatch.hidden = false;
    } else {
      el.listNoMatch.hidden = true;
      for (const acc of rows) {
        el.accountListBody.appendChild(
          renderAccountItem(acc, acc.id === appState.recommended_id, maskEmails, nowSec)
        );
      }
    }
  }

  /* Footer */
  el.footerSecurity.textContent = appState.dpapi_enabled
    ? `Windows DPAPI 加密库 · ${appState.vault_dir}`
    : `凭证库 · ${appState.vault_dir}`;
  el.toggleMinimizeToTray.checked = settings.minimize_to_tray !== false;
}

function tickCountdowns() {
  const nowSec = Math.floor(Date.now() / 1000);
  if (appState) {
    const filtering = activeFilter === "expiry";
    const count = updateExpiryNotice(appState.accounts || [], nowSec);
    if (filtering && (!count || count !== reminderCount)) renderState();
    reminderCount = count;
    document.querySelectorAll("[data-until]").forEach((badge) => updateRemaining(badge, nowSec));
  }
  document.querySelectorAll("[data-reset-ts]").forEach((node) => {
    const raw = node.dataset.resetTs;
    if (!raw) return;
    const ts = Number(raw);
    if (!Number.isFinite(ts)) return;
    if (node.id === "metricNextReset") {
      node.textContent = ts > nowSec ? formatDurationCompact(ts - nowSec) : "已到点";
    } else {
      node.textContent = formatResetInline({ resets_at: ts }, nowSec);
    }
  });
  document.querySelectorAll("[data-fetched-at]").forEach((node) => {
    const raw = node.dataset.fetchedAt;
    if (!raw) return;
    const ts = Number(raw);
    if (!Number.isFinite(ts)) return;
    node.textContent = formatRelativeFetch(ts, nowSec);
  });
}

/* Tauri IPC Actions */
async function loadState() {
  try {
    appState = await invoke("get_state");
    renderState();
  } catch (err) {
    showToast(String(err), true);
  } finally {
    if (!firstPaintRevealed) {
      firstPaintRevealed = true;
      requestAnimationFrame(() => {
        invoke("show_main_window").catch(() => {});
      });
    }
  }
}

async function handleRefreshAll() {
  if (refreshingAll) return;
  refreshingAll = true;
  refreshProgress = { done: 0, total: appState?.accounts?.length || 0 };
  renderState();
  try {
    appState = await invoke("refresh_all");
    showToast("已并发刷新全部账号实时额度");
  } catch (err) {
    showToast(String(err), true);
  } finally {
    refreshingAll = false;
    refreshProgress = null;
    renderState();
  }
}

async function handleRefreshOne(id) {
  if (refreshingIds.has(id)) return;
  refreshingIds.add(id);
  renderState();
  try {
    appState = await invoke("refresh_one", { id });
    showToast("已刷新实时额度");
  } catch (err) {
    showToast(String(err), true);
  } finally {
    refreshingIds.delete(id);
    renderState();
  }
}

async function handleSwitchTo(account) {
  try {
    const res = await invoke("switch_account", { id: account.id });
    appState = res.state;
    selectedAccountId = account.id;
    const out = res.outcome;
    if (out.desktop_restarted) {
      el.restartHintBanner.hidden = true;
      showToast(`已切换至「${out.switched_to_alias}」并重启 Codex 桌面端`);
    } else if (out.desktop_needs_manual_restart) {
      el.restartHintBanner.hidden = false;
      showToast(`已切换至「${out.switched_to_alias}」（重启桌面端后生效）`);
    } else {
      el.restartHintBanner.hidden = true;
      showToast(`已切换至「${out.switched_to_alias}」`);
    }
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

async function handleSwitchBest() {
  try {
    const res = await invoke("switch_best");
    appState = res.state;
    const out = res.outcome;
    selectedAccountId = out.switched_to_id;
    if (out.desktop_restarted) {
      el.restartHintBanner.hidden = true;
      showToast(`已切至「${out.switched_to_alias}」并重启桌面端`);
    } else if (out.desktop_needs_manual_restart) {
      el.restartHintBanner.hidden = false;
      showToast(`已切至「${out.switched_to_alias}」（重启桌面端后生效）`);
    } else {
      el.restartHintBanner.hidden = true;
      showToast(`已切至「${out.switched_to_alias}」`);
    }
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

async function handleRestartDesktop() {
  try {
    showToast("正在重启 Codex 桌面端...");
    appState = await invoke("restart_desktop");
    el.restartHintBanner.hidden = true;
    showToast("Codex 桌面端已重新启动");
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

async function handleImportCurrent(alias = "", notes = "") {
  try {
    showToast("正在导入当前账号并查询实时额度...");
    const res = await invoke("import_current", {
      alias: alias || null,
      notes: notes || null,
    });
    appState = res.state;
    closeAddModal();
    showToast(res.created ? `已导入「${res.alias}」并完成额度查询` : `已更新「${res.alias}」凭证与额度`);
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

async function patchSettings(patch) {
  try {
    appState = await invoke("update_settings", { patch });
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

/* Add Modal & OAuth Flow */
function setAddTab(tabName) {
  document.querySelectorAll(".seg-item").forEach((btn) => {
    const active = btn.dataset.tab === tabName;
    btn.classList.toggle("is-active", active);
    btn.setAttribute("aria-selected", String(active));
  });
  document.querySelectorAll(".tab-panel").forEach((panel) => {
    panel.hidden = panel.dataset.panel !== tabName;
  });
}

async function openAddModal(defaultTab = "oauth") {
  el.inputAlias.value = "";
  el.inputNotes.value = "";
  el.inputAuthPath.value = "";
  el.oauthErrorBox.hidden = true;
  el.oauthErrorBox.textContent = "";
  setAddTab(defaultTab);
  el.addModal.hidden = false;
  try {
    const loginView = await invoke("login_status");
    syncOAuthPanel(loginView);
  } catch {
    syncOAuthPanel({ phase: "idle" });
  }
}

function closeAddModal() {
  el.addModal.hidden = true;
}

function syncOAuthPanel(login) {
  const phase = login?.phase || "idle";
  if (phase === "starting" || phase === "pending") {
    el.oauthIdleBox.hidden = true;
    el.oauthPendingBox.hidden = false;
    el.oauthErrorBox.hidden = true;

    if (phase === "starting") {
      el.oauthStatusTitle.textContent = "正在隔离目录初始化官方登录会话...";
      el.oauthUrlGroup.hidden = true;
      el.deviceCodeGroup.hidden = true;
    } else if (login.mode === "chatgptDeviceCode") {
      el.oauthStatusTitle.textContent = "请在验证页面输入下方设备码完成授权...";
      el.oauthUrlGroup.hidden = true;
      el.deviceCodeGroup.hidden = false;
      currentVerifyUrl = login.verification_url || "";
      currentDeviceCode = login.user_code || "";
      el.deviceUserCode.textContent = currentDeviceCode;
    } else {
      el.oauthStatusTitle.textContent = "请在浏览器无痕窗口完成 OpenAI 登录授权...";
      el.deviceCodeGroup.hidden = true;
      el.oauthUrlGroup.hidden = false;
      currentAuthUrl = login.auth_url || "";
      el.oauthUrlText.textContent = currentAuthUrl;
    }
  } else if (phase === "completed") {
    el.oauthIdleBox.hidden = false;
    el.oauthPendingBox.hidden = true;
    closeAddModal();
    const name = login.completed_alias || login.completed_email || "新账号";
    showToast(`已成功登录并保存「${name}」`);
    invoke("login_reset").catch(() => {});
  } else {
    el.oauthIdleBox.hidden = false;
    el.oauthPendingBox.hidden = true;
    if (phase === "failed" && login.error) {
      el.oauthErrorBox.textContent = login.error;
      el.oauthErrorBox.hidden = false;
    }
  }
}

async function startOAuthFlow(mode) {
  el.oauthErrorBox.hidden = true;
  el.btnStartOAuth.disabled = true;
  el.btnStartDeviceCode.disabled = true;
  try {
    const view = await invoke("login_start", {
      mode,
      alias: el.inputAlias.value.trim() || null,
      notes: el.inputNotes.value.trim() || null,
    });
    syncOAuthPanel(view);
  } catch (err) {
    el.oauthErrorBox.textContent = String(err);
    el.oauthErrorBox.hidden = false;
  } finally {
    el.btnStartOAuth.disabled = false;
    el.btnStartDeviceCode.disabled = false;
  }
}

/* Edit Modal */
function openEditModal(account) {
  editingAccountId = account.id;
  el.editAliasInput.value = account.alias || "";
  el.editNotesInput.value = account.notes || "";
  el.editModal.hidden = false;
  el.editAliasInput.focus();
  el.editAliasInput.select();
}

function closeEditModal() {
  editingAccountId = null;
  el.editModal.hidden = true;
}

async function submitEditModal() {
  if (!editingAccountId) return;
  const alias = el.editAliasInput.value.trim();
  if (!alias) {
    showToast("账号别名不能为空", true);
    return;
  }
  try {
    appState = await invoke("update_account", {
      id: editingAccountId,
      alias,
      notes: el.editNotesInput.value.trim(),
    });
    closeEditModal();
    showToast("已保存账号信息");
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

/* Custom Delete Confirmation Modal */
function openDeleteModal(account) {
  pendingDeleteAccount = account;
  el.deleteModalCopy.textContent = `确认从凭证库移除账号「${account.alias}」吗？`;
  el.deleteModal.hidden = false;
}

function closeDeleteModal() {
  pendingDeleteAccount = null;
  el.deleteModal.hidden = true;
}

async function confirmDeleteAccount() {
  if (!pendingDeleteAccount) return;
  const target = pendingDeleteAccount;
  closeDeleteModal();
  try {
    appState = await invoke("delete_account", { id: target.id });
    showToast(`已移除「${target.alias}」`);
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
}

/* Window Controls */
async function syncMaximizedState() {
  if (!currentWin) return;
  try {
    const maximized = await currentWin.isMaximized();
    el.appShell.classList.toggle("is-maximized", maximized);
    setHidden(el.iconWinMax, maximized);
    setHidden(el.iconWinRestore, !maximized);
  } catch {
    // ignore
  }
}

el.btnWinMinimize.addEventListener("click", () => currentWin?.minimize());
el.btnWinMaximize.addEventListener("click", async () => {
  if (!currentWin) return;
  await currentWin.toggleMaximize();
  syncMaximizedState();
});
el.btnWinClose.addEventListener("click", () => currentWin?.close());
el.topbarDragSpacer.addEventListener("dblclick", async () => {
  if (!currentWin) return;
  await currentWin.toggleMaximize();
  syncMaximizedState();
});
window.addEventListener("resize", () => syncMaximizedState());

/* Toolbar & Action Events */
el.btnAddAccount.addEventListener("click", () => openAddModal("oauth"));
el.btnEmptyImport.addEventListener("click", () => handleImportCurrent());
el.btnEmptyOAuth.addEventListener("click", () => openAddModal("oauth"));
el.btnImportUnsaved.addEventListener("click", () => handleImportCurrent());
el.btnSwitchBest.addEventListener("click", handleSwitchBest);
el.btnRefreshAll.addEventListener("click", handleRefreshAll);
el.btnRestartDesktopNow.addEventListener("click", handleRestartDesktop);
el.btnTopRestartDesktop.addEventListener("click", handleRestartDesktop);
el.btnDismissRestartHint.addEventListener("click", () => {
  el.restartHintBanner.hidden = true;
});

el.btnToggleTheme.addEventListener("click", () => {
  const cur = document.documentElement.getAttribute("data-theme") || "dark";
  const next = cur === "dark" ? "light" : "dark";
  applyTheme(next);
  patchSettings({ theme: next });
});

el.btnToggleMask.addEventListener("click", () => {
  const next = !Boolean(appState?.settings?.mask_emails);
  patchSettings({ mask_emails: next });
});

el.selectAutoRefresh.addEventListener("change", () => {
  patchSettings({ auto_refresh_mins: Number(el.selectAutoRefresh.value) });
});

el.toggleRestartDesktop.addEventListener("change", () => {
  patchSettings({ restart_desktop_on_switch: el.toggleRestartDesktop.checked });
});

el.toggleMinimizeToTray.addEventListener("change", () => {
  patchSettings({ minimize_to_tray: el.toggleMinimizeToTray.checked });
});

/* Filters, Search & Sort */
el.btnExpiryOnly.addEventListener("click", () => {
  activeFilter = activeFilter === "expiry" ? "all" : "expiry";
  searchQuery = el.searchInput.value = "";
  renderState();
});

document.querySelectorAll(".filter-tab").forEach((tab) => {
  tab.addEventListener("click", () => {
    activeFilter = tab.dataset.filter || "all";
    renderState();
  });
});

el.searchInput.addEventListener("input", () => {
  searchQuery = el.searchInput.value;
  renderState();
});

el.btnSearchClear.addEventListener("click", () => {
  searchQuery = "";
  el.searchInput.value = "";
  el.searchInput.focus();
  renderState();
});

el.btnResetFilters.addEventListener("click", () => {
  activeFilter = "all";
  searchQuery = "";
  el.searchInput.value = "";
  renderState();
});

document.querySelectorAll(".col-sort").forEach((btn) => {
  btn.addEventListener("click", () => {
    const key = btn.dataset.sort;
    if (key === "smart") {
      sortBy = "smart";
      sortDir = "desc";
    } else if (sortBy === key) {
      sortDir = sortDir === "desc" ? "asc" : "desc";
    } else {
      sortBy = key;
      sortDir = key === "reset" || key === "subscription" ? "asc" : "desc";
    }
    renderState();
  });
});

/* Add Modal Events */
el.btnCloseAddModal.addEventListener("click", closeAddModal);
el.addModal.addEventListener("click", (e) => {
  if (e.target === el.addModal) closeAddModal();
});
document.querySelectorAll(".seg-item").forEach((btn) => {
  btn.addEventListener("click", () => setAddTab(btn.dataset.tab));
});

el.btnStartOAuth.addEventListener("click", () => startOAuthFlow("chatgpt"));
el.btnStartDeviceCode.addEventListener("click", () => startOAuthFlow("chatgptDeviceCode"));

el.btnCancelOAuth.addEventListener("click", async () => {
  try {
    const view = await invoke("login_cancel");
    syncOAuthPanel(view);
  } catch {
    syncOAuthPanel({ phase: "idle" });
  }
});

el.btnOpenAuthIncognito.addEventListener("click", async () => {
  if (!currentAuthUrl) return;
  try {
    const target = await invoke("open_url_incognito", { url: currentAuthUrl });
    showToast(`已在${target}打开官方登录页`);
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnOpenAuthDefault.addEventListener("click", async () => {
  if (!currentAuthUrl) return;
  try {
    await invoke("open_url_default", { url: currentAuthUrl });
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnCopyAuthUrl.addEventListener("click", async () => {
  if (!currentAuthUrl) return;
  try {
    await invoke("copy_to_clipboard", { text: currentAuthUrl });
    showToast("已复制登录链接");
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnOpenDeviceIncognito.addEventListener("click", async () => {
  if (!currentVerifyUrl) return;
  try {
    const target = await invoke("open_url_incognito", { url: currentVerifyUrl });
    showToast(`已在${target}打开验证页`);
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnOpenDeviceDefault.addEventListener("click", async () => {
  if (!currentVerifyUrl) return;
  try {
    await invoke("open_url_default", { url: currentVerifyUrl });
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnCopyDeviceCode.addEventListener("click", async () => {
  if (!currentDeviceCode) return;
  try {
    await invoke("copy_to_clipboard", { text: currentDeviceCode });
    showToast("已复制设备码");
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnModalImportCurrent.addEventListener("click", () => {
  handleImportCurrent(el.inputAlias.value.trim(), el.inputNotes.value.trim());
});

el.btnPickAuthFile.addEventListener("click", async () => {
  try {
    const picked = await invoke("pick_auth_file");
    if (picked) {
      el.inputAuthPath.value = picked;
    }
  } catch (err) {
    showToast(String(err), true);
  }
});

el.btnModalImportFile.addEventListener("click", async () => {
  const pathVal = el.inputAuthPath.value.trim();
  if (!pathVal) {
    showToast("请先浏览选择 auth.json 或输入文件路径", true);
    return;
  }
  try {
    showToast("正在导入凭证并查询额度...");
    const res = await invoke("import_file", {
      path: pathVal,
      authJson: null,
      alias: el.inputAlias.value.trim() || null,
      notes: el.inputNotes.value.trim() || null,
    });
    appState = res.state;
    closeAddModal();
    showToast(`已导入「${res.alias}」并更新实时额度`);
    renderState();
  } catch (err) {
    showToast(String(err), true);
  }
});

/* Edit & Delete Modals */
el.btnCloseEditModal.addEventListener("click", closeEditModal);
el.btnCancelEdit.addEventListener("click", closeEditModal);
el.editModal.addEventListener("click", (e) => {
  if (e.target === el.editModal) closeEditModal();
});
el.btnSaveEdit.addEventListener("click", submitEditModal);
[el.editAliasInput, el.editNotesInput].forEach((inp) => {
  inp.addEventListener("keydown", (e) => {
    if (e.key === "Enter") submitEditModal();
  });
});

el.btnCloseDeleteModal.addEventListener("click", closeDeleteModal);
el.btnCancelDelete.addEventListener("click", closeDeleteModal);
el.deleteModal.addEventListener("click", (e) => {
  if (e.target === el.deleteModal) closeDeleteModal();
});
el.btnConfirmDelete.addEventListener("click", confirmDeleteAccount);

/* Keyboard Navigation & Shortcuts */
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (!el.deleteModal.hidden) closeDeleteModal();
    else if (!el.editModal.hidden) closeEditModal();
    else if (!el.addModal.hidden) closeAddModal();
    else if (document.activeElement === el.searchInput) {
      el.searchInput.blur();
      if (searchQuery) {
        searchQuery = "";
        el.searchInput.value = "";
        renderState();
      }
    }
    return;
  }

  if (!el.deleteModal.hidden) {
    if (e.key === "Enter") {
      e.preventDefault();
      confirmDeleteAccount();
    }
    return;
  }

  const tag = (e.target?.tagName || "").toLowerCase();
  if (tag === "input" || tag === "textarea" || tag === "select") return;
  if (!el.addModal.hidden || !el.editModal.hidden) return;
  if (e.ctrlKey || e.metaKey || e.altKey) return;

  if (e.key === "/") {
    e.preventDefault();
    el.searchInput.focus();
    return;
  }
  if (e.key === "r" || e.key === "R") {
    e.preventDefault();
    handleRefreshAll();
    return;
  }
  if (e.key === "b" || e.key === "B") {
    e.preventDefault();
    if (!el.btnSwitchBest.disabled) handleSwitchBest();
    return;
  }
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    if (!visibleAccountsCache.length) return;
    e.preventDefault();
    const idx = visibleAccountsCache.findIndex((a) => a.id === selectedAccountId);
    const nextIdx =
      e.key === "ArrowDown"
        ? (idx + 1) % visibleAccountsCache.length
        : (idx <= 0 ? visibleAccountsCache.length - 1 : idx - 1);
    selectedAccountId = visibleAccountsCache[nextIdx].id;
    updateSelectionHighlight();
    return;
  }
  if (e.key === "Enter" && selectedAccountId) {
    const target = visibleAccountsCache.find((a) => a.id === selectedAccountId);
    if (target && !target.is_active) {
      e.preventDefault();
      handleSwitchTo(target);
    }
  }
});

/* Live Tauri Event Subscriptions */
async function setupEventListeners() {
  if (!tauriEvent?.listen) return;
  await tauriEvent.listen("quota-refresh-progress", (event) => {
    const payload = event.payload;
    if (!payload) return;
    refreshProgress = { done: payload.done, total: payload.total };
    if (payload.state) {
      appState = payload.state;
    }
    renderState();
  });

  await tauriEvent.listen("vault-state-changed", (event) => {
    if (event.payload) {
      appState = event.payload;
      renderState();
    }
  });

  await tauriEvent.listen("login-state-changed", (event) => {
    if (event.payload) {
      syncOAuthPanel(event.payload);
    }
  });
}

/* Boot */
setupEventListeners();
loadState();
syncMaximizedState();
setInterval(tickCountdowns, 1000);
