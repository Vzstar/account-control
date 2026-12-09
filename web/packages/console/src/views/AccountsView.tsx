import { useMemo, useState } from 'react';
import {
  Activity,
  ExternalLink,
  KeyRound,
  Lock,
  Plus,
  ShieldAlert,
  Trash2,
  Wrench,
} from 'lucide-react';
import {
  TEMPLATE_IDS,
  type ChannelAccount,
  type Persona,
  type ProxyEndpoint,
  type ProxyScheme,
  type TemplateId,
} from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import { AccountStatusBadge, Badge } from '../components/StatusBadge.js';
import {
  NOVNC_URL,
  PLATFORM_LABELS,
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

export function AccountsView({
  accounts,
  personas,
  proxies,
  onRefresh,
  onNotify,
}: AccountsViewProps) {
  const [subTab, setSubTab] = useState<SubTab>('accounts');
  const [busyKey, setBusyKey] = useState<string | null>(null);

  const [acctPersonaId, setAcctPersonaId] = useState('');
  const [acctDisplayName, setAcctDisplayName] = useState('');
  const [acctProxyId, setAcctProxyId] = useState('');
  const [acctDevDirect, setAcctDevDirect] = useState(false);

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
      if (acc.proxy_endpoint_id && acc.status !== 'archived') {
        map.set(acc.proxy_endpoint_id, acc);
      }
    }
    return map;
  }, [accounts]);

  const existingDevDirect = useMemo(
    () => accounts.find((a) => a.is_dev_direct && a.status !== 'archived'),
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
    if (!acctDevDirect && !acctProxyId) {
      onNotify(
        'amber',
        '请选择一个未绑定的独享代理节点，或显式勾选本地直连模式（dev_direct）。'
      );
      return;
    }

    await runAction('create-account', async () => {
      await api.createAccount({
        persona_id: resolvedPersonaId,
        platform: 'xiaohongshu',
        display_name: acctDisplayName.trim(),
        proxy_endpoint_id: acctDevDirect ? null : acctProxyId,
        is_dev_direct: acctDevDirect,
      });
      setAcctDisplayName('');
      setAcctProxyId('');
      setAcctDevDirect(false);
      await onRefresh();
      onNotify('emerald', '渠道账号登记成功。');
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
              {quarantinedAccounts.map((a) => a.display_name).join('、')} —— 仅暂停已熔断账号的待交付队列，请通过 noVNC 完成人工验证后解除熔断。
            </span>
          </div>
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
                强制执行独享静态代理绑定，或全局仅允许 1 个本地直连（dev_direct）调试账号。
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
                  独立浏览器会话隔离、独享网络出口、扫码登录与熔断人工接管。
                </p>
              </div>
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
            </div>

            {accounts.length === 0 ? (
              <div className="empty-state">
                尚未登记渠道账号。请先创建人设档案并导入代理节点（或使用本地直连模式）。
              </div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>账号</th>
                      <th>状态</th>
                      <th>所属人设</th>
                      <th>网络出口</th>
                      <th>最近探针巡检</th>
                      <th>运营操作</th>
                    </tr>
                  </thead>
                  <tbody>
                    {accounts.map((acc) => {
                      const persona = personaById.get(acc.persona_id);
                      const proxy = acc.proxy_endpoint_id
                        ? proxyById.get(acc.proxy_endpoint_id)
                        : null;
                      return (
                        <tr key={acc.id}>
                          <td>
                            <div style={{ fontWeight: 700 }}>{acc.display_name}</div>
                            <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                              {acc.id}
                            </div>
                          </td>
                          <td>
                            <div className="stack" style={{ gap: 4 }}>
                              <AccountStatusBadge status={acc.status} />
                              {acc.quarantine_reason && (
                                <span style={{ fontSize: 11, color: 'var(--rose)' }}>
                                  {acc.quarantine_reason}
                                </span>
                              )}
                            </div>
                          </td>
                          <td>{persona?.name ?? acc.persona_id}</td>
                          <td>
                            {acc.is_dev_direct ? (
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
                                {acc.proxy_endpoint_id ?? '未绑定'}
                              </span>
                            )}
                          </td>
                          <td>
                            {acc.last_canary_at ? (
                              <div>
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
                                title="触发后请通过 noVNC 完成小红书扫码登录"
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
                                  title="请先在 noVNC 中完成滑块验证或重登，再点击解除熔断"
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
                代理密码仅支持写入，由 Rust 核心使用 AEAD 加密落盘，列表查询接口永不明文回显。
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
