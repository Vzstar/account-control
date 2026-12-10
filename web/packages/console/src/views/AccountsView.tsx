import { Fragment, useMemo, useState } from 'react';
import {
  Activity,
  ChevronDown,
  ChevronUp,
  ExternalLink,
  KeyRound,
  Lock,
  Pencil,
  Plus,
  ShieldAlert,
  ShieldCheck,
  Trash2,
  Wrench,
} from 'lucide-react';
import {
  TEMPLATE_IDS,
  type ChannelAccount,
  type EnvironmentPreflightReport,
  type ExecutionBackend,
  type Persona,
  type ProxyEndpoint,
  type ProxyScheme,
  type TemplateId,
} from '@account-control/shared-types';
import { api, formatError, getRuntimeInfo } from '../api/client.js';
import {
  AccountStatusBadge,
  Badge,
  ExecutionBackendBadge,
  PreflightSeverityBadge,
  PreflightStatusBadge,
} from '../components/StatusBadge.js';
import {
  EXECUTION_BACKENDS,
  EXECUTION_BACKEND_META,
  NOVNC_URL,
  PLATFORM_LABELS,
  PREFLIGHT_STATUS_META,
  PROXY_SCHEME_LABELS,
  TEMPLATE_LABELS,
} from '../i18n/labels.js';

interface AccountsViewProps {
  accounts: ChannelAccount[];
  personas: Persona[];
  proxies: ProxyEndpoint[];
  onRefresh: () => Promise<void>;
  onNotify: (tone: 'emerald' | 'rose' | 'amber', text: string) => void;
}

type SubTab = 'accounts' | 'personas' | 'proxies';

function isExternalBackend(backend: ExecutionBackend): boolean {
  return backend === 'adspower' || backend === 'bitbrowser';
}

function maskFingerprintHash(hash?: string | null): string {
  if (!hash) return '—';
  const trimmed = hash.trim();
  if (trimmed.length <= 12) return trimmed;
  return `${trimmed.slice(0, 12)}••••`;
}

export function AccountsView({
  accounts,
  personas,
  proxies,
  onRefresh,
  onNotify,
}: AccountsViewProps) {
  const [subTab, setSubTab] = useState<SubTab>('accounts');
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const { isDesktop } = getRuntimeInfo();

  const [acctPersonaId, setAcctPersonaId] = useState('');
  const [acctDisplayName, setAcctDisplayName] = useState('');
  const [acctBackend, setAcctBackend] = useState<ExecutionBackend>('builtin_browser');
  const [acctExternalProfileId, setAcctExternalProfileId] = useState('');
  const [acctProxyId, setAcctProxyId] = useState('');
  const [acctDevDirect, setAcctDevDirect] = useState(false);

  const [editingAccountId, setEditingAccountId] = useState<string | null>(null);
  const [editDisplayName, setEditDisplayName] = useState('');
  const [editPersonaId, setEditPersonaId] = useState('');
  const [editBackend, setEditBackend] = useState<ExecutionBackend>('builtin_browser');
  const [editExternalProfileId, setEditExternalProfileId] = useState('');
  const [editProxyId, setEditProxyId] = useState('');
  const [editDevDirect, setEditDevDirect] = useState(false);

  const [expandedPreflightId, setExpandedPreflightId] = useState<string | null>(null);
  const [preflightReports, setPreflightReports] = useState<
    Record<string, EnvironmentPreflightReport | null>
  >({});
  const [loadingPreflightId, setLoadingPreflightId] = useState<string | null>(null);

  const [editingPersonaId, setEditingPersonaId] = useState<string | null>(null);
  const [personaName, setPersonaName] = useState('');
  const [personaTopic, setPersonaTopic] = useState('');
  const [personaTone, setPersonaTone] = useState('');
  const [personaTemplate, setPersonaTemplate] = useState<TemplateId>('checklist');
  const [personaPrimary, setPersonaPrimary] = useState('#1F2937');
  const [personaAccent, setPersonaAccent] = useState('#E11D48');
  const [personaBg, setPersonaBg] = useState('#FFFDF9');
  const [personaBadge, setPersonaBadge] = useState('效率笔记');

  const [proxyLabel, setProxyLabel] = useState('');
  const [proxyScheme, setProxyScheme] = useState<ProxyScheme>('http');
  const [proxyHost, setProxyHost] = useState('');
  const [proxyPort, setProxyPort] = useState('8080');
  const [proxyUser, setProxyUser] = useState('');
  const [proxyPass, setProxyPass] = useState('');

  const personaById = useMemo(
    () => new Map(personas.map((p) => [p.id, p])),
    [personas]
  );

  const proxyById = useMemo(
    () => new Map(proxies.map((p) => [p.id, p])),
    [proxies]
  );

  const boundProxyOwners = useMemo(() => {
    const map = new Map<string, ChannelAccount>();
    for (const acc of accounts) {
      if (
        acc.execution_backend === 'builtin_browser' &&
        acc.proxy_endpoint_id &&
        acc.status !== 'archived'
      ) {
        map.set(acc.proxy_endpoint_id, acc);
      }
    }
    return map;
  }, [accounts]);

  const existingDevDirect = useMemo(
    () =>
      accounts.find(
        (a) =>
          a.execution_backend === 'builtin_browser' &&
          a.is_dev_direct &&
          a.status !== 'archived'
      ),
    [accounts]
  );

  const quarantinedAccounts = useMemo(
    () => accounts.filter((a) => a.status === 'quarantined'),
    [accounts]
  );

  async function runAction(key: string, fn: () => Promise<void>) {
    setBusyKey(key);
    try {
      await fn();
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleCreateAccount(e: React.FormEvent) {
    e.preventDefault();
    const resolvedPersonaId = acctPersonaId || personas[0]?.id || '';
    if (!resolvedPersonaId) {
      onNotify('amber', '请先创建人设档案，再登记渠道账号。');
      return;
    }
    if (!acctDisplayName.trim()) {
      onNotify('amber', '请输入账号名称。');
      return;
    }

    if (isExternalBackend(acctBackend)) {
      if (!acctExternalProfileId.trim()) {
        onNotify(
          'amber',
          `使用 ${EXECUTION_BACKEND_META[acctBackend].shortLabel} 时必须填写唯一的外部环境 ID（external_profile_id）。`
        );
        return;
      }
    } else if (!acctDevDirect && !acctProxyId) {
      onNotify(
        'amber',
        '内置浏览器模式请选择未绑定的独享代理节点，或显式勾选本地直连模式（dev_direct）。'
      );
      return;
    }

    await runAction('create-account', async () => {
      await api.createAccount({
        persona_id: resolvedPersonaId,
        platform: 'xiaohongshu',
        display_name: acctDisplayName.trim(),
        execution_backend: acctBackend,
        ...(isExternalBackend(acctBackend)
          ? {
              external_profile_id: acctExternalProfileId.trim(),
              proxy_endpoint_id: null,
              is_dev_direct: false,
            }
          : {
              external_profile_id: null,
              proxy_endpoint_id: acctDevDirect ? null : acctProxyId,
              is_dev_direct: acctDevDirect,
            }),
      });
      setAcctDisplayName('');
      setAcctExternalProfileId('');
      setAcctProxyId('');
      setAcctDevDirect(false);
      await onRefresh();
      onNotify('emerald', '渠道账号登记成功，建议执行一次环境预检后再扫码登录。');
    });
  }

  function startEditAccount(acc: ChannelAccount) {
    setEditingAccountId(acc.id);
    setEditDisplayName(acc.display_name);
    setEditPersonaId(acc.persona_id);
    setEditBackend(acc.execution_backend ?? 'builtin_browser');
    setEditExternalProfileId(acc.external_profile_id ?? '');
    setEditProxyId(acc.proxy_endpoint_id ?? '');
    setEditDevDirect(Boolean(acc.is_dev_direct));
  }

  function cancelEditAccount() {
    setEditingAccountId(null);
  }

  async function handleSaveAccountEdit(acc: ChannelAccount) {
    if (!editDisplayName.trim()) {
      onNotify('amber', '账号名称不能为空。');
      return;
    }
    if (isExternalBackend(editBackend)) {
      if (!editExternalProfileId.trim()) {
        onNotify(
          'amber',
          `切换到 ${EXECUTION_BACKEND_META[editBackend].shortLabel} 时必须填写外部环境 ID。`
        );
        return;
      }
    } else if (!editDevDirect && !editProxyId) {
      onNotify('amber', '内置浏览器模式必须绑定独享代理节点或开启本地直连（dev_direct）。');
      return;
    }

    await runAction(`edit-account-${acc.id}`, async () => {
      await api.updateAccount(acc.id, {
        display_name: editDisplayName.trim(),
        persona_id: editPersonaId || acc.persona_id,
        execution_backend: editBackend,
        ...(isExternalBackend(editBackend)
          ? {
              external_profile_id: editExternalProfileId.trim(),
              proxy_endpoint_id: null,
              is_dev_direct: false,
            }
          : {
              external_profile_id: null,
              proxy_endpoint_id: editDevDirect ? null : editProxyId,
              is_dev_direct: editDevDirect,
            }),
      });
      setEditingAccountId(null);
      await onRefresh();
      onNotify(
        'emerald',
        `已更新账号「${editDisplayName.trim()}」的配置，若变更了后端或网络出口请重新执行环境预检。`
      );
    });
  }

  async function togglePreflightPanel(acc: ChannelAccount) {
    if (expandedPreflightId === acc.id) {
      setExpandedPreflightId(null);
      return;
    }
    setExpandedPreflightId(acc.id);
    if (acc.last_preflight_report) {
      setPreflightReports((prev) => ({
        ...prev,
        [acc.id]: acc.last_preflight_report ?? null,
      }));
      return;
    }
    if (acc.id in preflightReports) {
      return;
    }
    setLoadingPreflightId(acc.id);
    try {
      const report = await api.getAccountPreflight(acc.id);
      setPreflightReports((prev) => ({ ...prev, [acc.id]: report }));
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setLoadingPreflightId(null);
    }
  }

  async function handleRunPreflight(acc: ChannelAccount) {
    await runAction(`preflight-${acc.id}`, async () => {
      const report = await api.runAccountPreflight(acc.id);
      setPreflightReports((prev) => ({ ...prev, [acc.id]: report }));
      setExpandedPreflightId(acc.id);
      await onRefresh();
      const meta = PREFLIGHT_STATUS_META[report.status];
      const failCount = report.checks.filter((c) => c.severity === 'fail').length;
      const warnCount = report.checks.filter((c) => c.severity === 'warn').length;
      if (report.status === 'pass') {
        onNotify('emerald', `「${acc.display_name}」${meta.label}，全部检查项正常。`);
      } else if (report.status === 'warn') {
        onNotify(
          'amber',
          `「${acc.display_name}」${meta.label}（${warnCount} 项软告警，不阻断执行，建议展开查看）。`
        );
      } else {
        onNotify(
          'rose',
          `「${acc.display_name}」${meta.label}（命中 ${failCount} 项硬阻断，已暂停登录与草稿交付）。`
        );
      }
    });
  }

  function startEditPersona(p: Persona) {
    setEditingPersonaId(p.id);
    setPersonaName(p.name);
    setPersonaTopic(p.topic_positioning);
    setPersonaTone(p.tone_of_voice);
    setPersonaTemplate(p.default_template_id);
    setPersonaPrimary(p.style_config?.primary_color ?? '#1F2937');
    setPersonaAccent(p.style_config?.accent_color ?? '#E11D48');
    setPersonaBg(p.style_config?.background_color ?? '#FFFDF9');
    setPersonaBadge(p.style_config?.badge_text ?? '');
  }

  function resetPersonaForm() {
    setEditingPersonaId(null);
    setPersonaName('');
    setPersonaTopic('');
    setPersonaTone('');
    setPersonaTemplate('checklist');
    setPersonaPrimary('#1F2937');
    setPersonaAccent('#E11D48');
    setPersonaBg('#FFFDF9');
    setPersonaBadge('效率笔记');
  }

  async function handleSavePersona(e: React.FormEvent) {
    e.preventDefault();
    if (!personaName.trim() || !personaTopic.trim() || !personaTone.trim()) {
      onNotify('amber', '请填写人设名称、选题定位与语气风格。');
      return;
    }

    const payload = {
      name: personaName.trim(),
      topic_positioning: personaTopic.trim(),
      tone_of_voice: personaTone.trim(),
      default_template_id: personaTemplate,
      style_config: {
        primary_color: personaPrimary,
        accent_color: personaAccent,
        background_color: personaBg,
        badge_text: personaBadge.trim(),
      },
    };

    await runAction('save-persona', async () => {
      if (editingPersonaId) {
        await api.updatePersona(editingPersonaId, payload);
        onNotify('emerald', `已更新人设「${payload.name}」。`);
      } else {
        await api.createPersona(payload);
        onNotify('emerald', `已创建人设「${payload.name}」。`);
      }
      resetPersonaForm();
      await onRefresh();
    });
  }

  async function handleCreateProxy(e: React.FormEvent) {
    e.preventDefault();
    const portNum = Number.parseInt(proxyPort, 10);
    if (!proxyLabel.trim() || !proxyHost.trim() || Number.isNaN(portNum) || portNum <= 0) {
      onNotify('amber', '请填写节点标签、主机地址及有效端口。');
      return;
    }

    await runAction('create-proxy', async () => {
      await api.createProxy({
        label: proxyLabel.trim(),
        scheme: proxyScheme,
        host: proxyHost.trim(),
        port: portNum,
        ...(proxyUser.trim() ? { username: proxyUser.trim() } : {}),
        ...(proxyPass ? { password: proxyPass } : {}),
      });
      setProxyLabel('');
      setProxyHost('');
      setProxyPort('8080');
      setProxyUser('');
      setProxyPass('');
      await onRefresh();
      onNotify('emerald', '代理节点已导入（认证凭据已落盘加密）。');
    });
  }

  return (
    <div className="stack">
      {quarantinedAccounts.length > 0 && (
        <div className="banner banner-rose">
          <div className="row">
            <ShieldAlert size={16} />
            <strong>有 {quarantinedAccounts.length} 个渠道账号处于熔断状态：</strong>
            <span>
              {quarantinedAccounts.map((a) => a.display_name).join('、')} —— 仅暂停已熔断账号的待交付队列，
              {isDesktop
                ? '请点击「解除熔断」拉起对应浏览器窗口完成人工验证并恢复队列。'
                : '请通过本地浏览器或 noVNC 完成人工验证后点击「解除熔断」。'}
            </span>
          </div>
          {!isDesktop && (
            <a
              className="btn btn-sm btn-danger"
              href={NOVNC_URL}
              rel="noreferrer"
              style={{ textDecoration: 'none', flexShrink: 0 }}
              target="_blank"
            >
              <ExternalLink size={12} />
              打开 noVNC 接管
            </a>
          )}
        </div>
      )}

      <div className="row-between">
        <div className="tab-bar" style={{ marginBottom: 0 }}>
          <button
            className={`tab-btn ${subTab === 'accounts' ? 'active' : ''}`}
            onClick={() => setSubTab('accounts')}
            type="button"
          >
            渠道账号（{accounts.length}）
          </button>
          <button
            className={`tab-btn ${subTab === 'personas' ? 'active' : ''}`}
            onClick={() => setSubTab('personas')}
            type="button"
          >
            人设档案（{personas.length}）
          </button>
          <button
            className={`tab-btn ${subTab === 'proxies' ? 'active' : ''}`}
            onClick={() => setSubTab('proxies')}
            type="button"
          >
            代理节点（{proxies.length}）
          </button>
        </div>
      </div>

      {subTab === 'accounts' && (
        <div className="grid-sidebar">
          <form className="panel stack" onSubmit={handleCreateAccount}>
            <div>
              <h2 className="panel-title">登记渠道账号</h2>
              <p className="panel-subtitle">
                支持内置浏览器（独享代理 / 单一 dev_direct）与外部商业指纹浏览器（AdsPower / BitBrowser CDP 接管）。
              </p>
            </div>

            <div className="field">
              <label htmlFor="acct-persona">所属人设</label>
              <select
                id="acct-persona"
                className="select"
                value={acctPersonaId || personas[0]?.id || ''}
                onChange={(e) => setAcctPersonaId(e.target.value)}
              >
                {personas.length === 0 && <option value="">暂无人设档案</option>}
                {personas.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}（{TEMPLATE_LABELS[p.default_template_id]}）
                  </option>
                ))}
              </select>
            </div>

            <div className="field">
              <label htmlFor="acct-name">{PLATFORM_LABELS.xiaohongshu}账号名称</label>
              <input
                id="acct-name"
                className="input"
                placeholder="例如：效率实验笔记-01"
                value={acctDisplayName}
                onChange={(e) => setAcctDisplayName(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="acct-backend">执行后端（Execution Backend）</label>
              <select
                id="acct-backend"
                className="select"
                value={acctBackend}
                onChange={(e) => {
                  const next = e.target.value as ExecutionBackend;
                  setAcctBackend(next);
                  if (isExternalBackend(next)) {
                    setAcctProxyId('');
                    setAcctDevDirect(false);
                  } else {
                    setAcctExternalProfileId('');
                  }
                }}
              >
                {EXECUTION_BACKENDS.map((backend) => (
                  <option key={backend} value={backend}>
                    {EXECUTION_BACKEND_META[backend].label}
                  </option>
                ))}
              </select>
            </div>

            {isExternalBackend(acctBackend) ? (
              <>
                <div className="field">
                  <label htmlFor="acct-ext-profile">
                    外部环境 ID（external_profile_id）
                  </label>
                  <input
                    id="acct-ext-profile"
                    className="input mono"
                    placeholder={
                      acctBackend === 'adspower'
                        ? '例如：j1a2b3c4（AdsPower 环境 user_id）'
                        : '例如：2c9f8a...（BitBrowser 窗口 ID）'
                    }
                    value={acctExternalProfileId}
                    onChange={(e) => setAcctExternalProfileId(e.target.value)}
                  />
                </div>
                <div className="banner banner-blue" style={{ padding: '8px 10px', fontSize: 12 }}>
                  <div>
                    <strong>分权托管说明：</strong>
                    该账号的代理出口、硬件指纹与 Cookie 持久化完全由 {EXECUTION_BACKEND_META[acctBackend].shortLabel} 托管；Rust 核心仍强制执行外部环境 ID 唯一绑定、双层环境预检、异常熔断与草稿幂等对账。
                  </div>
                </div>
              </>
            ) : (
              <>
                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={acctDevDirect}
                    onChange={(e) => {
                      setAcctDevDirect(e.target.checked);
                      if (e.target.checked) setAcctProxyId('');
                    }}
                  />
                  <span>标记为本地直连调试账号（dev_direct，不走代理）</span>
                </label>

                {acctDevDirect && existingDevDirect && (
                  <div className="banner banner-amber" style={{ padding: '8px 10px', fontSize: 12 }}>
                    已有活跃的本地直连账号（{existingDevDirect.display_name}）；Rust 核心限制全局最多仅允许 1 个直连账号（重复提交将返回 HTTP 409）。
                  </div>
                )}

                {!acctDevDirect && (
                  <div className="field">
                    <label htmlFor="acct-proxy">独享代理节点</label>
                    <select
                      id="acct-proxy"
                      className="select"
                      value={acctProxyId}
                      onChange={(e) => setAcctProxyId(e.target.value)}
                    >
                      <option value="">请选择未绑定的静态代理...</option>
                      {proxies.map((proxy) => {
                        const owner = boundProxyOwners.get(proxy.id);
                        const disabled = Boolean(owner || proxy.bound_account_id);
                        return (
                          <option key={proxy.id} value={proxy.id} disabled={disabled}>
                            {proxy.label}（{proxy.scheme}://{proxy.host}:{proxy.port}）
                            {disabled
                              ? ` [已绑定：${owner?.display_name ?? proxy.bound_account_id}]`
                              : ''}
                          </option>
                        );
                      })}
                    </select>
                  </div>
                )}
              </>
            )}

            <button
              className="btn btn-accent"
              disabled={busyKey === 'create-account'}
              type="submit"
            >
              <Plus size={15} />
              登记账号
            </button>
          </form>

          <div className="panel">
            <div className="panel-header">
              <div>
                <h2 className="panel-title">{PLATFORM_LABELS.xiaohongshu}渠道账号</h2>
                <p className="panel-subtitle">
                  多执行后端隔离、双层环境预检（硬阻断/软告警）、扫码登录、探针巡检与熔断人工接管。
                </p>
              </div>
              {!isDesktop && (
                <a
                  className="btn btn-sm"
                  href={NOVNC_URL}
                  rel="noreferrer"
                  style={{ textDecoration: 'none' }}
                  target="_blank"
                  title={`扫码登录或熔断验证码接管窗口（${NOVNC_URL}）`}
                >
                  <ExternalLink size={13} />
                  打开 noVNC 接管
                </a>
              )}
            </div>

            {accounts.length === 0 ? (
              <div className="empty-state">
                尚未登记渠道账号。请先创建人设档案，再选择内置浏览器或 AdsPower / BitBrowser 外部环境登记账号。
              </div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>账号与人设</th>
                      <th>状态</th>
                      <th>执行后端与出口</th>
                      <th>环境预检</th>
                      <th>探针巡检</th>
                      <th>运营操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {accounts.map((acc) => {
                      const persona = personaById.get(acc.persona_id);
                      const proxy = acc.proxy_endpoint_id
                        ? proxyById.get(acc.proxy_endpoint_id)
                        : null;
                      const backend = acc.execution_backend ?? 'builtin_browser';
                      const isEditing = editingAccountId === acc.id;
                      const isPreflightExpanded = expandedPreflightId === acc.id;
                      const activeReport =
                        preflightReports[acc.id] ?? acc.last_preflight_report ?? null;

                      return (
                        <Fragment key={acc.id}>
                          <tr>
                            <td>
                              <div style={{ fontWeight: 700 }}>{acc.display_name}</div>
                              <div style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                                {persona?.name ?? acc.persona_id}
                              </div>
                              <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                {acc.id}
                              </div>
                            </td>

                            <td>
                              <div className="stack" style={{ gap: 4 }}>
                                <AccountStatusBadge status={acc.status} />
                                {acc.quarantine_reason && (
                                  <span style={{ fontSize: 11, color: 'var(--rose)', maxWidth: 180 }}>
                                    {acc.quarantine_reason}
                                  </span>
                                )}
                              </div>
                            </td>

                            <td>
                              <div className="stack" style={{ gap: 4 }}>
                                <ExecutionBackendBadge backend={backend} compact />
                                {isExternalBackend(backend) ? (
                                  <div className="mono" style={{ fontSize: 11, color: 'var(--ink-secondary)' }}>
                                    环境 ID：{acc.external_profile_id || '未填写'}
                                  </div>
                                ) : acc.is_dev_direct ? (
                                  <Badge tone="amber">本地直连</Badge>
                                ) : proxy ? (
                                  <div>
                                    <div style={{ fontWeight: 600, fontSize: 12 }}>{proxy.label}</div>
                                    <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                      {proxy.scheme}://{proxy.host}:{proxy.port}
                                    </div>
                                  </div>
                                ) : (
                                  <span className="mono" style={{ fontSize: 11 }}>
                                    {acc.proxy_endpoint_id ?? '未绑定代理'}
                                  </span>
                                )}
                              </div>
                            </td>

                            <td>
                              <div className="stack" style={{ gap: 4 }}>
                                <div className="row" style={{ gap: 6 }}>
                                  <PreflightStatusBadge status={acc.last_preflight_status} />
                                  <button
                                    className="btn-link"
                                    onClick={() => void togglePreflightPanel(acc)}
                                    type="button"
                                  >
                                    {isPreflightExpanded ? (
                                      <>
                                        收起
                                        <ChevronUp size={12} />
                                      </>
                                    ) : (
                                      <>
                                        详情
                                        <ChevronDown size={12} />
                                      </>
                                    )}
                                  </button>
                                </div>
                                {acc.last_preflight_at ? (
                                  <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                    {acc.last_preflight_at}
                                  </div>
                                ) : (
                                  <span style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                    尚未执行预检
                                  </span>
                                )}
                              </div>
                            </td>

                            <td>
                              {acc.last_canary_at ? (
                                <div className="stack" style={{ gap: 4 }}>
                                  <Badge tone={acc.last_canary_ok ? 'emerald' : 'rose'}>
                                    {acc.last_canary_ok ? '健康' : '异常'}
                                  </Badge>
                                  <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                    {acc.last_canary_at}
                                  </div>
                                </div>
                              ) : (
                                <span style={{ fontSize: 12, color: 'var(--ink-muted)' }}>未巡检</span>
                              )}
                            </td>

                            <td>
                              <div className="row" style={{ gap: 6 }}>
                                <button
                                  className="btn btn-sm btn-primary"
                                  disabled={busyKey !== null}
                                  onClick={() => void handleRunPreflight(acc)}
                                  title="执行网络出口、IP 碰撞、WebRTC、WebDriver 与指纹隔离预检"
                                  type="button"
                                >
                                  <ShieldCheck size={13} />
                                  {busyKey === `preflight-${acc.id}` ? '预检中...' : '环境预检'}
                                </button>

                                <button
                                  className="btn btn-sm"
                                  disabled={busyKey !== null}
                                  onClick={() =>
                                    isEditing ? cancelEditAccount() : startEditAccount(acc)
                                  }
                                  title="编辑账号名称、所属人设、执行后端及代理/外部环境绑定"
                                  type="button"
                                >
                                  <Pencil size={13} />
                                  {isEditing ? '收起编辑' : '编辑配置'}
                                </button>

                                <button
                                  className="btn btn-sm"
                                  disabled={busyKey !== null}
                                  onClick={() =>
                                    runAction(`login-${acc.id}`, async () => {
                                      await api.triggerAccountLogin(acc.id);
                                      await onRefresh();
                                      onNotify(
                                        'emerald',
                                        `已完成「${acc.display_name}」的扫码登录流程。`
                                      );
                                    })
                                  }
                                  title={
                                    isDesktop
                                      ? '触发后将在本机打开对应浏览器或指纹环境窗口完成小红书扫码登录'
                                      : '触发后请通过浏览器或 noVNC 完成小红书扫码登录'
                                  }
                                  type="button"
                                >
                                  <KeyRound size={13} />
                                  扫码登录
                                </button>

                                {acc.status === 'quarantined' && (
                                  <button
                                    className="btn btn-sm btn-danger"
                                    disabled={busyKey !== null}
                                    onClick={() =>
                                      runAction(`resolve-${acc.id}`, async () => {
                                        await api.resolveAccountQuarantine(acc.id);
                                        await onRefresh();
                                        onNotify(
                                          'emerald',
                                          `已解除「${acc.display_name}」的熔断状态，排队交付已恢复。`
                                        );
                                      })
                                    }
                                    title="拉起接管窗口完成滑块验证或重登，并恢复排队交付"
                                    type="button"
                                  >
                                    <Wrench size={13} />
                                    解除熔断
                                  </button>
                                )}

                                <button
                                  className="btn btn-sm"
                                  disabled={busyKey !== null}
                                  onClick={() =>
                                    runAction(`canary-${acc.id}`, async () => {
                                      const res = await api.runAccountCanary(acc.id);
                                      await onRefresh();
                                      onNotify(
                                        res.ok ? 'emerald' : 'rose',
                                        res.ok
                                          ? `「${acc.display_name}」探针巡检正常。`
                                          : `「${acc.display_name}」探针巡检异常：${res.message ?? res.canary_checks?.details ?? '请查看审计日志'}`
                                      );
                                    })
                                  }
                                  type="button"
                                >
                                  <Activity size={13} />
                                  探针巡检
                                </button>
                              </div>
                            </td>
                          </tr>

                          {isEditing && (
                            <tr className="detail-row">
                              <td colSpan={6}>
                                <div className="inline-edit-panel stack">
                                  <div className="row-between">
                                    <strong>编辑账号配置 · {acc.display_name}</strong>
                                    <button
                                      className="btn btn-sm"
                                      onClick={cancelEditAccount}
                                      type="button"
                                    >
                                      取消
                                    </button>
                                  </div>

                                  <div className="grid-3">
                                    <div className="field">
                                      <label htmlFor={`edit-name-${acc.id}`}>账号名称</label>
                                      <input
                                        id={`edit-name-${acc.id}`}
                                        className="input"
                                        value={editDisplayName}
                                        onChange={(e) => setEditDisplayName(e.target.value)}
                                      />
                                    </div>

                                    <div className="field">
                                      <label htmlFor={`edit-persona-${acc.id}`}>所属人设</label>
                                      <select
                                        id={`edit-persona-${acc.id}`}
                                        className="select"
                                        value={editPersonaId}
                                        onChange={(e) => setEditPersonaId(e.target.value)}
                                      >
                                        {personas.map((p) => (
                                          <option key={p.id} value={p.id}>
                                            {p.name}
                                          </option>
                                        ))}
                                      </select>
                                    </div>

                                    <div className="field">
                                      <label htmlFor={`edit-backend-${acc.id}`}>执行后端</label>
                                      <select
                                        id={`edit-backend-${acc.id}`}
                                        className="select"
                                        value={editBackend}
                                        onChange={(e) => {
                                          const next = e.target.value as ExecutionBackend;
                                          setEditBackend(next);
                                          if (isExternalBackend(next)) {
                                            setEditProxyId('');
                                            setEditDevDirect(false);
                                          } else {
                                            setEditExternalProfileId('');
                                          }
                                        }}
                                      >
                                        {EXECUTION_BACKENDS.map((b) => (
                                          <option key={b} value={b}>
                                            {EXECUTION_BACKEND_META[b].label}
                                          </option>
                                        ))}
                                      </select>
                                    </div>
                                  </div>

                                  {isExternalBackend(editBackend) ? (
                                    <div className="grid-2">
                                      <div className="field">
                                        <label htmlFor={`edit-ext-${acc.id}`}>
                                          外部环境 ID（external_profile_id）
                                        </label>
                                        <input
                                          id={`edit-ext-${acc.id}`}
                                          className="input mono"
                                          placeholder="填写唯一外部指纹环境 ID"
                                          value={editExternalProfileId}
                                          onChange={(e) =>
                                            setEditExternalProfileId(e.target.value)
                                          }
                                        />
                                      </div>
                                      <div className="banner banner-blue" style={{ padding: '8px 10px', fontSize: 12 }}>
                                        切换至 {EXECUTION_BACKEND_META[editBackend].shortLabel} 后，代理与 Cookie 由外部浏览器托管，Rust 核心保留唯一环境 ID 约束、环境预检与熔断保护。
                                      </div>
                                    </div>
                                  ) : (
                                    <div className="grid-2">
                                      <div className="field">
                                        <label htmlFor={`edit-proxy-${acc.id}`}>独享代理节点</label>
                                        <select
                                          id={`edit-proxy-${acc.id}`}
                                          className="select"
                                          disabled={editDevDirect}
                                          value={editProxyId}
                                          onChange={(e) => setEditProxyId(e.target.value)}
                                        >
                                          <option value="">请选择未绑定的静态代理...</option>
                                          {proxies.map((px) => {
                                            const owner = boundProxyOwners.get(px.id);
                                            const occupiedByOther =
                                              Boolean(owner && owner.id !== acc.id) ||
                                              Boolean(
                                                px.bound_account_id &&
                                                  px.bound_account_id !== acc.id
                                              );
                                            return (
                                              <option
                                                key={px.id}
                                                value={px.id}
                                                disabled={occupiedByOther}
                                              >
                                                {px.label}（{px.scheme}://{px.host}:{px.port}）
                                                {occupiedByOther
                                                  ? ` [已绑定：${owner?.display_name ?? px.bound_account_id}]`
                                                  : ''}
                                              </option>
                                            );
                                          })}
                                        </select>
                                      </div>

                                      <div className="stack" style={{ gap: 6, justifyContent: 'center' }}>
                                        <label className="checkbox-row">
                                          <input
                                            type="checkbox"
                                            checked={editDevDirect}
                                            onChange={(e) => {
                                              setEditDevDirect(e.target.checked);
                                              if (e.target.checked) setEditProxyId('');
                                            }}
                                          />
                                          <span>本地直连调试账号（dev_direct）</span>
                                        </label>
                                        {editDevDirect &&
                                          existingDevDirect &&
                                          existingDevDirect.id !== acc.id && (
                                            <span style={{ fontSize: 12, color: 'var(--amber)' }}>
                                              注意：账号「{existingDevDirect.display_name}」已占用全局唯一的 dev_direct 配额。
                                            </span>
                                          )}
                                      </div>
                                    </div>
                                  )}

                                  <div className="row-between">
                                    <span style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
                                      修改执行后端、外部环境 ID 或代理节点后，原预检缓存会自动失效，需重新执行环境预检。
                                    </span>
                                    <button
                                      className="btn btn-sm btn-accent"
                                      disabled={busyKey !== null}
                                      onClick={() => void handleSaveAccountEdit(acc)}
                                      type="button"
                                    >
                                      {busyKey === `edit-account-${acc.id}`
                                        ? '保存中...'
                                        : '保存账号配置'}
                                    </button>
                                  </div>
                                </div>
                              </td>
                            </tr>
                          )}

                          {isPreflightExpanded && (
                            <tr className="detail-row">
                              <td colSpan={6}>
                                <div className="preflight-panel stack">
                                  <div className="row-between">
                                    <div className="row" style={{ gap: 8 }}>
                                      <strong>环境预检报告详情 · {acc.display_name}</strong>
                                      <PreflightStatusBadge
                                        status={activeReport?.status ?? acc.last_preflight_status}
                                      />
                                      <ExecutionBackendBadge
                                        backend={activeReport?.execution_backend ?? backend}
                                        compact
                                      />
                                    </div>
                                    <div className="row" style={{ gap: 8 }}>
                                      {activeReport?.checked_at && (
                                        <span className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                          检测时间：{activeReport.checked_at}
                                        </span>
                                      )}
                                      <button
                                        className="btn btn-sm btn-primary"
                                        disabled={busyKey !== null}
                                        onClick={() => void handleRunPreflight(acc)}
                                        type="button"
                                      >
                                        <ShieldCheck size={12} />
                                        立即重跑预检
                                      </button>
                                    </div>
                                  </div>

                                  {loadingPreflightId === acc.id ? (
                                    <div style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
                                      正在加载环境预检报告...
                                    </div>
                                  ) : !activeReport ? (
                                    <div className="empty-state" style={{ padding: 18 }}>
                                      该账号暂无环境预检报告，请点击上方「立即重跑预检」完成隔离与网络出口验证。
                                    </div>
                                  ) : (
                                    <>
                                      <div className="preflight-meta-grid">
                                        <div className="metric-card">
                                          <div className="metric-label">观测出口 IP</div>
                                          <div className="preflight-metric-val mono">
                                            {activeReport.observed_egress_ip || '未获取'}
                                          </div>
                                          {activeReport.datacenter_ip !== null &&
                                            activeReport.datacenter_ip !== undefined && (
                                              <div className="preflight-metric-sub">
                                                {activeReport.datacenter_ip
                                                  ? '疑似机房/数据中心 IP'
                                                  : '住宅/常规网络特征'}
                                              </div>
                                            )}
                                        </div>

                                        <div className="metric-card">
                                          <div className="metric-label">代理延迟</div>
                                          <div className="preflight-metric-val mono">
                                            {activeReport.proxy_latency_ms !== null &&
                                            activeReport.proxy_latency_ms !== undefined
                                              ? `${activeReport.proxy_latency_ms} ms`
                                              : '—'}
                                          </div>
                                          <div className="preflight-metric-sub">
                                            阈值：超过 1500 ms 触发软告警
                                          </div>
                                        </div>

                                        <div className="metric-card">
                                          <div className="metric-label">出口地理 / 时区</div>
                                          <div className="preflight-metric-val mono">
                                            {[
                                              activeReport.observed_geo_country,
                                              activeReport.observed_geo_timezone,
                                            ]
                                              .filter(Boolean)
                                              .join(' · ') || '—'}
                                          </div>
                                          <div className="preflight-metric-sub mono">
                                            浏览器：
                                            {[
                                              activeReport.browser_timezone,
                                              activeReport.browser_locale,
                                            ]
                                              .filter(Boolean)
                                              .join(' / ') || '—'}
                                          </div>
                                        </div>

                                        <div className="metric-card">
                                          <div className="metric-label">WebDriver 特征</div>
                                          <div className="preflight-metric-val">
                                            {activeReport.webdriver_detected === true ? (
                                              <Badge tone="rose">已暴露 (true)</Badge>
                                            ) : activeReport.webdriver_detected === false ? (
                                              <Badge tone="emerald">未检出 (false)</Badge>
                                            ) : (
                                              <Badge tone="slate">未知</Badge>
                                            )}
                                          </div>
                                        </div>

                                        <div className="metric-card">
                                          <div className="metric-label">WebRTC 探测 IP</div>
                                          <div className="preflight-metric-val mono">
                                            {activeReport.webrtc_ips.length > 0
                                              ? activeReport.webrtc_ips.join(', ')
                                              : '未检出外泄'}
                                          </div>
                                        </div>

                                        <div className="metric-card">
                                          <div className="metric-label">脱敏指纹哈希前缀</div>
                                          <div
                                            className="preflight-metric-val mono"
                                            title="完整指纹哈希仅用于同宿主机/外部环境碰撞检测"
                                          >
                                            {maskFingerprintHash(activeReport.fingerprint_hash)}
                                          </div>
                                        </div>
                                      </div>

                                      <div className="stack" style={{ gap: 8 }}>
                                        <strong style={{ fontSize: 13 }}>
                                          分项检查清单（共 {activeReport.checks.length} 项）
                                        </strong>
                                        <div className="preflight-check-list">
                                          {activeReport.checks.map((chk) => (
                                            <div
                                              key={chk.id}
                                              className={`preflight-check-item preflight-check-${chk.severity}`}
                                            >
                                              <div className="row-between">
                                                <div className="row" style={{ gap: 8 }}>
                                                  <PreflightSeverityBadge
                                                    severity={chk.severity}
                                                  />
                                                  <strong>{chk.label}</strong>
                                                  <span className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                                    {chk.id}
                                                  </span>
                                                </div>
                                                <span style={{ fontSize: 12, fontWeight: 600 }}>
                                                  {chk.passed ? '已通过' : chk.severity === 'fail' ? '阻断执行' : '需关注'}
                                                </span>
                                              </div>
                                              <div className="preflight-check-msg">{chk.message}</div>
                                              {chk.detail && (
                                                <div className="preflight-check-detail mono">
                                                  {chk.detail}
                                                </div>
                                              )}
                                            </div>
                                          ))}
                                        </div>
                                      </div>
                                    </>
                                  )}
                                </div>
                              </td>
                            </tr>
                          )}
                        </Fragment>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </div>
      )}

      {subTab === 'personas' && (
        <div className="grid-sidebar">
          <form className="panel stack" onSubmit={handleSavePersona}>
            <div className="row-between">
              <h2 className="panel-title">
                {editingPersonaId ? '编辑人设档案' : '新建人设档案'}
              </h2>
              {editingPersonaId && (
                <button
                  className="btn btn-sm"
                  onClick={resetPersonaForm}
                  type="button"
                >
                  取消编辑
                </button>
              )}
            </div>

            <div className="field">
              <label htmlFor="p-name">人设名称</label>
              <input
                id="p-name"
                className="input"
                placeholder="例如：极简效率实验室"
                value={personaName}
                onChange={(e) => setPersonaName(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="p-topic">选题定位</label>
              <textarea
                id="p-topic"
                className="textarea"
                placeholder="描述目标受众、垂直领域方向与内容切入角度..."
                value={personaTopic}
                onChange={(e) => setPersonaTopic(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="p-tone">语气风格</label>
              <input
                id="p-tone"
                className="input"
                placeholder="例如：冷静克制、步骤清晰、少废话"
                value={personaTone}
                onChange={(e) => setPersonaTone(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="p-tpl">默认 3:4 卡片模板</label>
              <select
                id="p-tpl"
                className="select"
                value={personaTemplate}
                onChange={(e) => setPersonaTemplate(e.target.value as TemplateId)}
              >
                {TEMPLATE_IDS.map((tpl) => (
                  <option key={tpl} value={tpl}>
                    {TEMPLATE_LABELS[tpl]}
                  </option>
                ))}
              </select>
            </div>

            <div className="grid-2" style={{ gap: 10 }}>
              <div className="field">
                <label htmlFor="p-primary">主色调</label>
                <input
                  id="p-primary"
                  className="input mono"
                  value={personaPrimary}
                  onChange={(e) => setPersonaPrimary(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="p-accent">强调色</label>
                <input
                  id="p-accent"
                  className="input mono"
                  value={personaAccent}
                  onChange={(e) => setPersonaAccent(e.target.value)}
                />
              </div>
            </div>

            <div className="grid-2" style={{ gap: 10 }}>
              <div className="field">
                <label htmlFor="p-bg">背景色</label>
                <input
                  id="p-bg"
                  className="input mono"
                  value={personaBg}
                  onChange={(e) => setPersonaBg(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="p-badge">卡片角标文案</label>
                <input
                  id="p-badge"
                  className="input"
                  value={personaBadge}
                  onChange={(e) => setPersonaBadge(e.target.value)}
                />
              </div>
            </div>

            <button
              className="btn btn-primary"
              disabled={busyKey === 'save-persona'}
              type="submit"
            >
              {editingPersonaId ? '保存人设修改' : '创建人设'}
            </button>
          </form>

          <div className="panel">
            <div className="panel-header">
              <div>
                <h2 className="panel-title">内容人设档案</h2>
                <p className="panel-subtitle">
                  定义账号差异化表达风格、默认图文模板与视觉配色方案。
                </p>
              </div>
            </div>

            {personas.length === 0 ? (
              <div className="empty-state">暂未配置人设档案。</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>人设</th>
                      <th>定位与语气</th>
                      <th>默认模板</th>
                      <th>视觉配色</th>
                      <th>操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {personas.map((p) => (
                      <tr key={p.id}>
                        <td>
                          <div style={{ fontWeight: 700 }}>{p.name}</div>
                          <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                            {p.id}
                          </div>
                        </td>
                        <td>
                          <div>{p.topic_positioning}</div>
                          <div style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
                            语气：{p.tone_of_voice}
                          </div>
                        </td>
                        <td>
                          <Badge tone="slate">{TEMPLATE_LABELS[p.default_template_id]}</Badge>
                        </td>
                        <td>
                          <div className="swatch-row">
                            <span
                              className="swatch"
                              style={{ background: p.style_config?.primary_color }}
                              title="主色调"
                            />
                            <span
                              className="swatch"
                              style={{ background: p.style_config?.accent_color }}
                              title="强调色"
                            />
                            <span
                              className="swatch"
                              style={{ background: p.style_config?.background_color }}
                              title="背景色"
                            />
                            <span style={{ fontSize: 12, marginLeft: 4 }}>
                              {p.style_config?.badge_text}
                            </span>
                          </div>
                        </td>
                        <td>
                          <button
                            className="btn btn-sm"
                            onClick={() => startEditPersona(p)}
                            type="button"
                          >
                            编辑
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </div>
      )}

      {subTab === 'proxies' && (
        <div className="grid-sidebar">
          <form className="panel stack" onSubmit={handleCreateProxy}>
            <div>
              <h2 className="panel-title">导入静态代理节点</h2>
              <p className="panel-subtitle">
                代理密码仅支持写入，由 Rust 核心使用 AEAD 加密落盘，列表查询接口永不明文回显（仅适用于内置浏览器模式）。
              </p>
            </div>

            <div className="field">
              <label htmlFor="px-label">节点标签</label>
              <input
                id="px-label"
                className="input"
                placeholder="例如：上海静态-01"
                value={proxyLabel}
                onChange={(e) => setProxyLabel(e.target.value)}
              />
            </div>

            <div className="grid-2" style={{ gap: 10 }}>
              <div className="field">
                <label htmlFor="px-scheme">协议类型</label>
                <select
                  id="px-scheme"
                  className="select"
                  value={proxyScheme}
                  onChange={(e) => setProxyScheme(e.target.value as ProxyScheme)}
                >
                  <option value="http">{PROXY_SCHEME_LABELS.http}</option>
                  <option value="socks5">{PROXY_SCHEME_LABELS.socks5}</option>
                </select>
              </div>
              <div className="field">
                <label htmlFor="px-port">端口</label>
                <input
                  id="px-port"
                  className="input mono"
                  value={proxyPort}
                  onChange={(e) => setProxyPort(e.target.value)}
                />
              </div>
            </div>

            <div className="field">
              <label htmlFor="px-host">主机 / IP</label>
              <input
                id="px-host"
                className="input mono"
                placeholder="198.51.100.10"
                value={proxyHost}
                onChange={(e) => setProxyHost(e.target.value)}
              />
            </div>

            <div className="grid-2" style={{ gap: 10 }}>
              <div className="field">
                <label htmlFor="px-user">用户名（选填）</label>
                <input
                  id="px-user"
                  className="input mono"
                  value={proxyUser}
                  onChange={(e) => setProxyUser(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="px-pass">密码（选填）</label>
                <input
                  id="px-pass"
                  type="password"
                  className="input mono"
                  value={proxyPass}
                  onChange={(e) => setProxyPass(e.target.value)}
                />
              </div>
            </div>

            <button
              className="btn btn-primary"
              disabled={busyKey === 'create-proxy'}
              type="submit"
            >
              <Plus size={15} />
              导入代理节点
            </button>
          </form>

          <div className="panel">
            <div className="panel-header">
              <div>
                <h2 className="panel-title">代理节点列表</h2>
                <p className="panel-subtitle">
                  已绑定到活跃渠道账号的代理节点不可直接删除（接口将返回 HTTP 409）。
                </p>
              </div>
            </div>

            {proxies.length === 0 ? (
              <div className="empty-state">尚未导入代理节点。</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>标签</th>
                      <th>节点地址</th>
                      <th>认证凭据</th>
                      <th>绑定状态</th>
                      <th>操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {proxies.map((px) => {
                      const owner = boundProxyOwners.get(px.id);
                      const isBound = Boolean(owner || px.bound_account_id);
                      return (
                        <tr key={px.id}>
                          <td>
                            <div style={{ fontWeight: 700 }}>{px.label}</div>
                            <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                              {px.id}
                            </div>
                          </td>
                          <td className="mono">
                            {px.scheme}://{px.host}:{px.port}
                          </td>
                          <td>
                            {px.has_credentials ? (
                              <Badge tone="emerald">
                                <Lock size={11} />
                                {px.username ? `${px.username}:••••••` : '已加密'}
                              </Badge>
                            ) : (
                              <Badge tone="slate">免认证</Badge>
                            )}
                          </td>
                          <td>
                            {isBound ? (
                              <Badge tone="blue">
                                已绑定：{owner?.display_name ?? px.bound_account_id}
                              </Badge>
                            ) : (
                              <Badge tone="slate">空闲</Badge>
                            )}
                          </td>
                          <td>
                            <button
                              className="btn btn-sm btn-danger"
                              disabled={busyKey !== null}
                              onClick={() =>
                                runAction(`del-proxy-${px.id}`, async () => {
                                  await api.deleteProxy(px.id);
                                  await onRefresh();
                                  onNotify('emerald', `已删除代理节点「${px.label}」。`);
                                })
                              }
                              type="button"
                            >
                              <Trash2 size={13} />
                              删除
                            </button>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
