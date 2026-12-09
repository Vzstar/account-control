import { useMemo, useState } from 'react';
import {
  Activity,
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

  // Create Channel Account state
  const [acctPersonaId, setAcctPersonaId] = useState('');
  const [acctDisplayName, setAcctDisplayName] = useState('');
  const [acctProxyId, setAcctProxyId] = useState('');
  const [acctDevDirect, setAcctDevDirect] = useState(false);

  // Create / Edit Persona state
  const [editingPersonaId, setEditingPersonaId] = useState<string | null>(null);
  const [personaName, setPersonaName] = useState('');
  const [personaTopic, setPersonaTopic] = useState('');
  const [personaTone, setPersonaTone] = useState('');
  const [personaTemplate, setPersonaTemplate] = useState<TemplateId>('checklist');
  const [personaPrimary, setPersonaPrimary] = useState('#1F2937');
  const [personaAccent, setPersonaAccent] = useState('#E11D48');
  const [personaBg, setPersonaBg] = useState('#FFFDF9');
  const [personaBadge, setPersonaBadge] = useState('效率笔记');

  // Create Proxy state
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
      onNotify('amber', 'Create a Persona before adding a Channel Account.');
      return;
    }
    if (!acctDisplayName.trim()) {
      onNotify('amber', 'Display name is required.');
      return;
    }
    if (!acctDevDirect && !acctProxyId) {
      onNotify(
        'amber',
        'Select an exclusive unbound Proxy Endpoint or explicitly enable dev_direct.'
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
      onNotify('emerald', 'Channel Account registered.');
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
      onNotify('amber', 'Name, topic positioning, and tone of voice are required.');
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
        onNotify('emerald', `Updated Persona "${payload.name}".`);
      } else {
        await api.createPersona(payload);
        onNotify('emerald', `Created Persona "${payload.name}".`);
      }
      resetPersonaForm();
      await onRefresh();
    });
  }

  async function handleCreateProxy(e: React.FormEvent) {
    e.preventDefault();
    const portNum = Number.parseInt(proxyPort, 10);
    if (!proxyLabel.trim() || !proxyHost.trim() || Number.isNaN(portNum) || portNum <= 0) {
      onNotify('amber', 'Label, host, and valid port are required.');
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
      onNotify('emerald', 'Proxy Endpoint imported (credentials encrypted at rest).');
    });
  }

  return (
    <div className="stack">
      {quarantinedAccounts.length > 0 && (
        <div className="banner banner-rose">
          <div className="row">
            <ShieldAlert size={16} />
            <strong>
              {quarantinedAccounts.length} Channel Account
              {quarantinedAccounts.length > 1 ? 's' : ''} in Account Quarantine:
            </strong>
            <span>
              {quarantinedAccounts.map((a) => a.display_name).join(', ')} — queued deliveries paused
              strictly for quarantined accounts.
            </span>
          </div>
        </div>
      )}

      <div className="row-between">
        <div className="tab-bar" style={{ marginBottom: 0 }}>
          <button
            className={`tab-btn ${subTab === 'accounts' ? 'active' : ''}`}
            onClick={() => setSubTab('accounts')}
            type="button"
          >
            Channel Accounts ({accounts.length})
          </button>
          <button
            className={`tab-btn ${subTab === 'personas' ? 'active' : ''}`}
            onClick={() => setSubTab('personas')}
            type="button"
          >
            Personas ({personas.length})
          </button>
          <button
            className={`tab-btn ${subTab === 'proxies' ? 'active' : ''}`}
            onClick={() => setSubTab('proxies')}
            type="button"
          >
            Proxy Endpoints ({proxies.length})
          </button>
        </div>
      </div>

      {subTab === 'accounts' && (
        <div className="grid-sidebar">
          <form className="panel stack" onSubmit={handleCreateAccount}>
            <div>
              <h2 className="panel-title">Register Channel Account</h2>
              <p className="panel-subtitle">
                Enforces ADR-0003 exclusive Proxy Endpoint binding or single dev_direct account.
              </p>
            </div>

            <div className="field">
              <label htmlFor="acct-persona">Persona</label>
              <select
                id="acct-persona"
                className="select"
                value={acctPersonaId || personas[0]?.id || ''}
                onChange={(e) => setAcctPersonaId(e.target.value)}
              >
                {personas.length === 0 && <option value="">No Personas yet</option>}
                {personas.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name} ({p.default_template_id})
                  </option>
                ))}
              </select>
            </div>

            <div className="field">
              <label htmlFor="acct-name">Xiaohongshu Display Name</label>
              <input
                id="acct-name"
                className="input"
                placeholder="e.g. 效率实验笔记-01"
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
              <span>Flag as single dev_direct account (no proxy)</span>
            </label>

            {acctDevDirect && existingDevDirect && (
              <div className="banner banner-amber" style={{ padding: '8px 10px', fontSize: 12 }}>
                Another dev_direct account ({existingDevDirect.display_name}) is already active;
                Rust Core enforces at most one dev_direct account (HTTP 409).
              </div>
            )}

            {!acctDevDirect && (
              <div className="field">
                <label htmlFor="acct-proxy">Exclusive Proxy Endpoint</label>
                <select
                  id="acct-proxy"
                  className="select"
                  value={acctProxyId}
                  onChange={(e) => setAcctProxyId(e.target.value)}
                >
                  <option value="">Select an unbound static proxy...</option>
                  {proxies.map((proxy) => {
                    const owner = boundProxyOwners.get(proxy.id);
                    const disabled = Boolean(owner || proxy.bound_account_id);
                    return (
                      <option key={proxy.id} value={proxy.id} disabled={disabled}>
                        {proxy.label} ({proxy.scheme}://{proxy.host}:{proxy.port})
                        {disabled
                          ? ` [Bound: ${owner?.display_name ?? proxy.bound_account_id}]`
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
              Register Account
            </button>
          </form>

          <div className="panel">
            <div className="panel-header">
              <div>
                <h2 className="panel-title">Xiaohongshu Channel Accounts</h2>
                <p className="panel-subtitle">
                  Isolated browser sessions, exclusive network egress, interactive login &amp;
                  quarantine takeover.
                </p>
              </div>
            </div>

            {accounts.length === 0 ? (
              <div className="empty-state">
                No Channel Accounts registered. Import a Proxy Endpoint (or use dev_direct) and
                create a Persona to begin.
              </div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>Account</th>
                      <th>Status</th>
                      <th>Persona</th>
                      <th>Network Egress</th>
                      <th>Last Canary Probe</th>
                      <th>Operator Controls</th>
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
                              <Badge tone="amber">dev_direct</Badge>
                            ) : proxy ? (
                              <div>
                                <div style={{ fontWeight: 600, fontSize: 12 }}>{proxy.label}</div>
                                <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                  {proxy.scheme}://{proxy.host}:{proxy.port}
                                </div>
                              </div>
                            ) : (
                              <span className="mono" style={{ fontSize: 11 }}>
                                {acc.proxy_endpoint_id ?? 'unbound'}
                              </span>
                            )}
                          </td>
                          <td>
                            {acc.last_canary_at ? (
                              <div>
                                <Badge tone={acc.last_canary_ok ? 'emerald' : 'rose'}>
                                  {acc.last_canary_ok ? 'healthy' : 'failed'}
                                </Badge>
                                <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                                  {acc.last_canary_at}
                                </div>
                              </div>
                            ) : (
                              <span style={{ fontSize: 12, color: 'var(--ink-muted)' }}>Not run</span>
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
                                      `Interactive login flow completed for ${acc.display_name}.`
                                    );
                                  })
                                }
                                type="button"
                              >
                                <KeyRound size={13} />
                                Login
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
                                        `Quarantine resolved and queue resumed for ${acc.display_name}.`
                                      );
                                    })
                                  }
                                  type="button"
                                >
                                  <Wrench size={13} />
                                  Resolve Quarantine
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
                                        ? `Canary Probe healthy for ${acc.display_name}.`
                                        : `Canary Probe failed for ${acc.display_name}: ${res.message ?? res.canary_checks?.details ?? 'check audit log'}`
                                    );
                                  })
                                }
                                type="button"
                              >
                                <Activity size={13} />
                                Canary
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
                {editingPersonaId ? 'Edit Persona' : 'Create Persona'}
              </h2>
              {editingPersonaId && (
                <button
                  className="btn btn-sm"
                  onClick={resetPersonaForm}
                  type="button"
                >
                  Cancel Edit
                </button>
              )}
            </div>

            <div className="field">
              <label htmlFor="p-name">Persona Name</label>
              <input
                id="p-name"
                className="input"
                placeholder="e.g. 极简效率实验室"
                value={personaName}
                onChange={(e) => setPersonaName(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="p-topic">Topic Positioning</label>
              <textarea
                id="p-topic"
                className="textarea"
                placeholder="Target audience, vertical themes, content angle..."
                value={personaTopic}
                onChange={(e) => setPersonaTopic(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="p-tone">Tone of Voice</label>
              <input
                id="p-tone"
                className="input"
                placeholder="e.g. 冷静克制、步骤清晰、少废话"
                value={personaTone}
                onChange={(e) => setPersonaTone(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="p-tpl">Default 3:4 Card Template</label>
              <select
                id="p-tpl"
                className="select"
                value={personaTemplate}
                onChange={(e) => setPersonaTemplate(e.target.value as TemplateId)}
              >
                {TEMPLATE_IDS.map((tpl) => (
                  <option key={tpl} value={tpl}>
                    {tpl}
                  </option>
                ))}
              </select>
            </div>

            <div className="grid-2" style={{ gap: 10 }}>
              <div className="field">
                <label htmlFor="p-primary">Primary Color</label>
                <input
                  id="p-primary"
                  className="input mono"
                  value={personaPrimary}
                  onChange={(e) => setPersonaPrimary(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="p-accent">Accent Color</label>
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
                <label htmlFor="p-bg">Background Color</label>
                <input
                  id="p-bg"
                  className="input mono"
                  value={personaBg}
                  onChange={(e) => setPersonaBg(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="p-badge">Card Badge Text</label>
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
              {editingPersonaId ? 'Save Persona Changes' : 'Create Persona'}
            </button>
          </form>

          <div className="panel">
            <div className="panel-header">
              <div>
                <h2 className="panel-title">Editorial Personas</h2>
                <p className="panel-subtitle">
                  Defines account differentiation tone, default template, and visual palette.
                </p>
              </div>
            </div>

            {personas.length === 0 ? (
              <div className="empty-state">No Personas defined yet.</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>Persona</th>
                      <th>Positioning &amp; Tone</th>
                      <th>Template</th>
                      <th>Style Palette</th>
                      <th>Actions</th>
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
                            Tone: {p.tone_of_voice}
                          </div>
                        </td>
                        <td>
                          <Badge tone="slate">{p.default_template_id}</Badge>
                        </td>
                        <td>
                          <div className="swatch-row">
                            <span
                              className="swatch"
                              style={{ background: p.style_config?.primary_color }}
                              title="Primary"
                            />
                            <span
                              className="swatch"
                              style={{ background: p.style_config?.accent_color }}
                              title="Accent"
                            />
                            <span
                              className="swatch"
                              style={{ background: p.style_config?.background_color }}
                              title="Background"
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
                            Edit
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
              <h2 className="panel-title">Import Static Proxy Endpoint</h2>
              <p className="panel-subtitle">
                Passwords are write-only, encrypted via AEAD in Rust Core, and never returned by
                GET /api/v1/proxies.
              </p>
            </div>

            <div className="field">
              <label htmlFor="px-label">Label</label>
              <input
                id="px-label"
                className="input"
                placeholder="e.g. SH-Static-01"
                value={proxyLabel}
                onChange={(e) => setProxyLabel(e.target.value)}
              />
            </div>

            <div className="grid-2" style={{ gap: 10 }}>
              <div className="field">
                <label htmlFor="px-scheme">Scheme</label>
                <select
                  id="px-scheme"
                  className="select"
                  value={proxyScheme}
                  onChange={(e) => setProxyScheme(e.target.value as ProxyScheme)}
                >
                  <option value="http">http</option>
                  <option value="socks5">socks5</option>
                </select>
              </div>
              <div className="field">
                <label htmlFor="px-port">Port</label>
                <input
                  id="px-port"
                  className="input mono"
                  value={proxyPort}
                  onChange={(e) => setProxyPort(e.target.value)}
                />
              </div>
            </div>

            <div className="field">
              <label htmlFor="px-host">Host / IP</label>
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
                <label htmlFor="px-user">Username (optional)</label>
                <input
                  id="px-user"
                  className="input mono"
                  value={proxyUser}
                  onChange={(e) => setProxyUser(e.target.value)}
                />
              </div>
              <div className="field">
                <label htmlFor="px-pass">Password (optional)</label>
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
              Import Proxy Endpoint
            </button>
          </form>

          <div className="panel">
            <div className="panel-header">
              <div>
                <h2 className="panel-title">Proxy Endpoints</h2>
                <p className="panel-subtitle">
                  Deleting a proxy bound to an active Channel Account is rejected with HTTP 409.
                </p>
              </div>
            </div>

            {proxies.length === 0 ? (
              <div className="empty-state">No Proxy Endpoints imported yet.</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>Label</th>
                      <th>Endpoint</th>
                      <th>Credentials</th>
                      <th>Binding</th>
                      <th>Actions</th>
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
                                {px.username ? `${px.username}:••••••` : 'masked'}
                              </Badge>
                            ) : (
                              <Badge tone="slate">no_auth</Badge>
                            )}
                          </td>
                          <td>
                            {isBound ? (
                              <Badge tone="blue">
                                Bound: {owner?.display_name ?? px.bound_account_id}
                              </Badge>
                            ) : (
                              <Badge tone="slate">available</Badge>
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
                                  onNotify('emerald', `Deleted Proxy Endpoint "${px.label}".`);
                                })
                              }
                              type="button"
                            >
                              <Trash2 size={13} />
                              Delete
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
