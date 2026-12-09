import { useEffect, useMemo, useState } from 'react';
import {
  Play,
  Plus,
  RefreshCw,
  Save,
  Scale,
  Search,
  Trash2,
} from 'lucide-react';
import type {
  AuditEvent,
  ChannelAccount,
  DraftDelivery,
  ProhibitedRule,
  ReconcileDeliveryRequest,
} from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import { Badge, DeliveryStatusBadge } from '../components/StatusBadge.js';

interface DeliveriesAuditViewProps {
  deliveries: DraftDelivery[];
  accounts: ChannelAccount[];
  auditEvents: AuditEvent[];
  complianceRules: ProhibitedRule[];
  onRefresh: () => Promise<void>;
  onNotify: (tone: 'emerald' | 'rose' | 'amber', text: string) => void;
}

type SubTab = 'deliveries' | 'rules' | 'audit';
type DeliveryFilter = 'all' | 'attention' | 'active' | 'delivered';

export function DeliveriesAuditView({
  deliveries,
  accounts,
  auditEvents,
  complianceRules,
  onRefresh,
  onNotify,
}: DeliveriesAuditViewProps) {
  const [subTab, setSubTab] = useState<SubTab>('deliveries');
  const [deliveryFilter, setDeliveryFilter] = useState<DeliveryFilter>('all');
  const [busyKey, setBusyKey] = useState<string | null>(null);

  // Manual reconciliation drawer state
  const [reconcilingId, setReconcilingId] = useState<string | null>(null);
  const [reconcileMode, setReconcileMode] =
    useState<NonNullable<ReconcileDeliveryRequest['resolution']>>('probe');
  const [reconcileDraftId, setReconcileDraftId] = useState('');
  const [reconcileNote, setReconcileNote] = useState('');

  // Prohibited rules editor state
  const [editableRules, setEditableRules] = useState<ProhibitedRule[]>(complianceRules);
  const [newPattern, setNewPattern] = useState('');
  const [newIsRegex, setNewIsRegex] = useState(false);
  const [newCategory, setNewCategory] = useState('xiaohongshu');
  const [newDescription, setNewDescription] = useState('');

  // Audit filter
  const [auditQuery, setAuditQuery] = useState('');
  const [expandedAuditId, setExpandedAuditId] = useState<string | null>(null);

  useEffect(() => {
    setEditableRules(complianceRules);
  }, [complianceRules]);

  const accountNameById = useMemo(
    () => new Map(accounts.map((a) => [a.id, a.display_name])),
    [accounts]
  );

  const attentionCount = useMemo(
    () =>
      deliveries.filter(
        (d) =>
          d.status === 'needs_manual_reconciliation' ||
          d.status === 'ambiguous' ||
          d.status === 'failed_permanent'
      ).length,
    [deliveries]
  );

  const filteredDeliveries = useMemo(() => {
    switch (deliveryFilter) {
      case 'attention':
        return deliveries.filter(
          (d) =>
            d.status === 'needs_manual_reconciliation' ||
            d.status === 'ambiguous' ||
            d.status === 'failed_permanent'
        );
      case 'active':
        return deliveries.filter(
          (d) =>
            d.status === 'scheduled' ||
            d.status === 'leased' ||
            d.status === 'uploading' ||
            d.status === 'submitting'
        );
      case 'delivered':
        return deliveries.filter((d) => d.status === 'delivered');
      default:
        return deliveries;
    }
  }, [deliveries, deliveryFilter]);

  const filteredAuditEvents = useMemo(() => {
    const q = auditQuery.trim().toLowerCase();
    const sorted = [...auditEvents].sort((a, b) =>
      (b.created_at ?? '').localeCompare(a.created_at ?? '')
    );
    if (!q) return sorted;
    return sorted.filter(
      (ev) =>
        ev.event_type.toLowerCase().includes(q) ||
        (ev.message ?? '').toLowerCase().includes(q) ||
        (ev.account_id ?? '').toLowerCase().includes(q) ||
        (ev.entity_id ?? '').toLowerCase().includes(q)
    );
  }, [auditEvents, auditQuery]);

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

  function handleAddRule(e: React.FormEvent) {
    e.preventDefault();
    const pattern = newPattern.trim();
    if (!pattern) {
      onNotify('amber', 'Rule pattern is required.');
      return;
    }
    if (newIsRegex) {
      try {
        new RegExp(pattern);
      } catch (err) {
        onNotify(
          'rose',
          `Invalid regex pattern: ${err instanceof Error ? err.message : String(err)}`
        );
        return;
      }
    }

    setEditableRules((prev) => [
      ...prev,
      {
        pattern,
        is_regex: newIsRegex,
        category: newCategory.trim() || 'custom',
        description: newDescription.trim() || undefined,
        enabled: true,
      },
    ]);
    setNewPattern('');
    setNewIsRegex(false);
    setNewDescription('');
  }

  async function handleSaveRules() {
    for (const rule of editableRules) {
      if (rule.is_regex) {
        try {
          new RegExp(rule.pattern);
        } catch (err) {
          onNotify(
            'rose',
            `Invalid regex "${rule.pattern}": ${err instanceof Error ? err.message : String(err)}`
          );
          return;
        }
      }
    }
    await runAction('save-rules', async () => {
      await api.putComplianceRules(editableRules);
      await onRefresh();
      onNotify('emerald', `Saved ${editableRules.length} local Compliance Gate rule(s).`);
    });
  }

  async function handleSubmitReconciliation(deliveryId: string) {
    await runAction(`reconcile-${deliveryId}`, async () => {
      await api.reconcileDelivery(deliveryId, {
        resolution: reconcileMode,
        ...(reconcileDraftId.trim() ? { remote_draft_id: reconcileDraftId.trim() } : {}),
        ...(reconcileNote.trim() ? { note: reconcileNote.trim() } : {}),
      });
      setReconcilingId(null);
      setReconcileDraftId('');
      setReconcileNote('');
      await onRefresh();
      onNotify('emerald', `DeliveryReconciliation executed for delivery ${deliveryId}.`);
    });
  }

  return (
    <div className="stack">
      <div className="row-between">
        <div className="tab-bar" style={{ marginBottom: 0 }}>
          <button
            className={`tab-btn ${subTab === 'deliveries' ? 'active' : ''}`}
            onClick={() => setSubTab('deliveries')}
            type="button"
          >
            Draft Deliveries ({deliveries.length})
          </button>
          <button
            className={`tab-btn ${subTab === 'rules' ? 'active' : ''}`}
            onClick={() => setSubTab('rules')}
            type="button"
          >
            Prohibited Rules ({editableRules.length})
          </button>
          <button
            className={`tab-btn ${subTab === 'audit' ? 'active' : ''}`}
            onClick={() => setSubTab('audit')}
            type="button"
          >
            Audit Events ({auditEvents.length})
          </button>
        </div>

        <div className="row">
          {subTab === 'deliveries' && (
            <button
              className="btn btn-sm"
              disabled={busyKey !== null}
              onClick={() =>
                runAction('scheduler-tick', async () => {
                  await api.triggerSchedulerTick();
                  await onRefresh();
                  onNotify('emerald', 'Triggered deterministic scheduler tick.');
                })
              }
              type="button"
            >
              <Play size={13} />
              Scheduler Tick
            </button>
          )}
          <button className="btn btn-sm" onClick={() => void onRefresh()} type="button">
            <RefreshCw size={13} />
            Refresh
          </button>
        </div>
      </div>

      {subTab === 'deliveries' && (
        <div className="stack">
          <div className="panel row-between" style={{ padding: '10px 14px' }}>
            <div className="tab-bar" style={{ marginBottom: 0 }}>
              <button
                className={`tab-btn ${deliveryFilter === 'all' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('all')}
                type="button"
              >
                All ({deliveries.length})
              </button>
              <button
                className={`tab-btn ${deliveryFilter === 'attention' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('attention')}
                type="button"
              >
                Needs Attention ({attentionCount})
              </button>
              <button
                className={`tab-btn ${deliveryFilter === 'active' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('active')}
                type="button"
              >
                In-Flight / Scheduled
              </button>
              <button
                className={`tab-btn ${deliveryFilter === 'delivered' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('delivered')}
                type="button"
              >
                Delivered
              </button>
            </div>
            <span style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
              Phase 1 terminates strictly in Xiaohongshu draft box (ADR-0002).
            </span>
          </div>

          {reconcilingId && (
            <div className="panel stack" style={{ borderColor: '#fecaca', background: '#fffafb' }}>
              <div className="row-between">
                <div>
                  <h3 className="panel-title">
                    Delivery Reconciliation — <span className="mono">{reconcilingId}</span>
                  </h3>
                  <p className="panel-subtitle">
                    Re-probe the remote Xiaohongshu draft box or record operator-verified status
                    without risking duplicate drafts (ADR-0003).
                  </p>
                </div>
                <button
                  className="btn btn-sm"
                  onClick={() => setReconcilingId(null)}
                  type="button"
                >
                  Close
                </button>
              </div>

              <div className="grid-2">
                <div className="field">
                  <label htmlFor="rec-mode">Reconciliation Action</label>
                  <select
                    id="rec-mode"
                    className="select"
                    value={reconcileMode}
                    onChange={(e) =>
                      setReconcileMode(
                        e.target.value as NonNullable<ReconcileDeliveryRequest['resolution']>
                      )
                    }
                  >
                    <option value="probe">Run Remote Draft-Box Lookup (probe)</option>
                    <option value="mark_delivered">
                      Operator Verified Present — Mark Delivered
                    </option>
                    <option value="mark_absent_retry">
                      Operator Verified Absent — Re-queue Retry
                    </option>
                    <option value="mark_failed">Mark Permanent Failure</option>
                  </select>
                </div>

                <div className="field">
                  <label htmlFor="rec-draft">Remote Draft ID (optional / for mark_delivered)</label>
                  <input
                    id="rec-draft"
                    className="input mono"
                    placeholder="e.g. xhs_draft_..."
                    value={reconcileDraftId}
                    onChange={(e) => setReconcileDraftId(e.target.value)}
                  />
                </div>
              </div>

              <div className="row">
                <input
                  className="input"
                  style={{ flex: 1 }}
                  placeholder="Optional operator audit note..."
                  value={reconcileNote}
                  onChange={(e) => setReconcileNote(e.target.value)}
                />
                <button
                  className="btn btn-accent"
                  disabled={busyKey !== null}
                  onClick={() => void handleSubmitReconciliation(reconcilingId)}
                  type="button"
                >
                  <Scale size={14} />
                  Execute DeliveryReconciliation
                </button>
              </div>
            </div>
          )}

          <div className="panel">
            {filteredDeliveries.length === 0 ? (
              <div className="empty-state">No Draft Deliveries match the selected filter.</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>Idempotency Key &amp; Account</th>
                      <th>Status</th>
                      <th>Remote Draft ID</th>
                      <th>Scheduled At</th>
                      <th>Attempts</th>
                      <th>Last Error</th>
                      <th>Reconciliation</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filteredDeliveries.map((d) => {
                      const needsReconcile =
                        d.status === 'needs_manual_reconciliation' ||
                        d.status === 'ambiguous';
                      return (
                        <tr key={d.id}>
                          <td>
                            <div className="mono" style={{ fontSize: 12, fontWeight: 700 }}>
                              {d.idempotency_key}
                            </div>
                            <div style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
                              {d.account_display_name ??
                                accountNameById.get(d.account_id) ??
                                d.account_id}
                            </div>
                          </td>
                          <td>
                            <DeliveryStatusBadge status={d.status} />
                          </td>
                          <td className="mono" style={{ fontSize: 12 }}>
                            {d.remote_draft_id || '—'}
                          </td>
                          <td className="mono" style={{ fontSize: 12 }}>
                            {d.scheduled_at || '—'}
                          </td>
                          <td className="mono">{d.attempt_count}</td>
                          <td
                            style={{
                              maxWidth: 260,
                              fontSize: 12,
                              color: d.last_error ? 'var(--rose)' : 'var(--ink-muted)',
                            }}
                          >
                            {d.last_error || '—'}
                          </td>
                          <td>
                            {needsReconcile ? (
                              <button
                                className="btn btn-sm btn-danger"
                                disabled={busyKey !== null}
                                onClick={() => {
                                  setReconcilingId(d.id);
                                  setReconcileMode('probe');
                                  setReconcileDraftId(d.remote_draft_id ?? '');
                                }}
                                type="button"
                              >
                                <Scale size={13} />
                                DeliveryReconciliation
                              </button>
                            ) : (
                              <button
                                className="btn btn-sm"
                                disabled={busyKey !== null}
                                onClick={() =>
                                  runAction(`reconcile-quick-${d.id}`, async () => {
                                    await api.reconcileDelivery(d.id, { resolution: 'probe' });
                                    await onRefresh();
                                    onNotify('emerald', `Re-checked delivery ${d.id}.`);
                                  })
                                }
                                type="button"
                              >
                                Re-probe
                              </button>
                            )}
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

      {subTab === 'rules' && (
        <div className="grid-sidebar">
          <form className="panel stack" onSubmit={handleAddRule}>
            <div>
              <h2 className="panel-title">Add Prohibited Rule</h2>
              <p className="panel-subtitle">
                Evaluated locally by the Rust Compliance Gate before Human Review Gate.
              </p>
            </div>

            <div className="field">
              <label htmlFor="r-pat">Term or Regular Expression</label>
              <input
                id="r-pat"
                className="input mono"
                placeholder="e.g. 全网第一 or 绝对(有效|保底)"
                value={newPattern}
                onChange={(e) => setNewPattern(e.target.value)}
              />
            </div>

            <label className="checkbox-row">
              <input
                type="checkbox"
                checked={newIsRegex}
                onChange={(e) => setNewIsRegex(e.target.checked)}
              />
              <span>Treat pattern as regular expression</span>
            </label>

            <div className="field">
              <label htmlFor="r-cat">Category</label>
              <input
                id="r-cat"
                className="input"
                value={newCategory}
                onChange={(e) => setNewCategory(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="r-desc">Description (optional)</label>
              <input
                id="r-desc"
                className="input"
                placeholder="e.g. Advertising Law superlative claim"
                value={newDescription}
                onChange={(e) => setNewDescription(e.target.value)}
              />
            </div>

            <button className="btn btn-primary" type="submit">
              <Plus size={14} />
              Add Rule to Draft List
            </button>
          </form>

          <div className="panel stack">
            <div className="panel-header" style={{ marginBottom: 0 }}>
              <div>
                <h2 className="panel-title">Local Prohibited Ruleset</h2>
                <p className="panel-subtitle">
                  Click Save Ruleset to persist changes via PUT /api/v1/compliance-rules.
                </p>
              </div>
              <button
                className="btn btn-accent"
                disabled={busyKey === 'save-rules'}
                onClick={() => void handleSaveRules()}
                type="button"
              >
                <Save size={14} />
                {busyKey === 'save-rules' ? 'Saving...' : 'Save Ruleset'}
              </button>
            </div>

            {editableRules.length === 0 ? (
              <div className="empty-state">No local prohibited rules configured yet.</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>Pattern</th>
                      <th>Mode</th>
                      <th>Category</th>
                      <th>Description</th>
                      <th>Actions</th>
                    </tr>
                  </thead>
                  <tbody>
                    {editableRules.map((rule, idx) => (
                      <tr key={`${rule.pattern}-${idx}`}>
                        <td className="mono" style={{ fontWeight: 700 }}>
                          {rule.pattern}
                        </td>
                        <td>
                          <Badge tone={rule.is_regex ? 'blue' : 'slate'}>
                            {rule.is_regex ? 'regex' : 'literal'}
                          </Badge>
                        </td>
                        <td>{rule.category || 'default'}</td>
                        <td style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                          {rule.description || '—'}
                        </td>
                        <td>
                          <button
                            className="btn btn-sm btn-danger"
                            onClick={() =>
                              setEditableRules((prev) => prev.filter((_, i) => i !== idx))
                            }
                            type="button"
                          >
                            <Trash2 size={12} />
                            Remove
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

      {subTab === 'audit' && (
        <div className="panel stack">
          <div className="row-between">
            <div>
              <h2 className="panel-title">Chronological Audit Events</h2>
              <p className="panel-subtitle">
                Execution timeline, Account Quarantine triggers, Canary Probes, Delivery
                Reconciliation, and outbound Webhook alerts.
              </p>
            </div>
            <div className="row" style={{ minWidth: 280 }}>
              <Search size={14} color="var(--ink-muted)" />
              <input
                className="input"
                placeholder="Filter by event_type, account_id, message..."
                value={auditQuery}
                onChange={(e) => setAuditQuery(e.target.value)}
              />
            </div>
          </div>

          {filteredAuditEvents.length === 0 ? (
            <div className="empty-state">No Audit Events recorded.</div>
          ) : (
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Timestamp</th>
                    <th>Event Type</th>
                    <th>Entity / Account</th>
                    <th>Summary</th>
                    <th>Payload</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredAuditEvents.map((ev) => {
                    const isExpanded = expandedAuditId === ev.id;
                    const tone =
                      ev.severity === 'error' ||
                      ev.event_type.includes('quarantine') ||
                      ev.event_type.includes('fail')
                        ? 'rose'
                        : ev.severity === 'warning' ||
                            ev.event_type.includes('reconcil') ||
                            ev.event_type.includes('ambiguous')
                          ? 'amber'
                          : 'slate';

                    return (
                      <tr key={ev.id}>
                        <td className="mono" style={{ fontSize: 11, whiteSpace: 'nowrap' }}>
                          {ev.created_at}
                        </td>
                        <td>
                          <Badge tone={tone}>{ev.event_type}</Badge>
                        </td>
                        <td className="mono" style={{ fontSize: 11 }}>
                          {ev.account_id
                            ? accountNameById.get(ev.account_id) ?? ev.account_id
                            : ev.entity_id || '—'}
                        </td>
                        <td style={{ fontSize: 13 }}>{ev.message || '—'}</td>
                        <td>
                          {ev.payload !== undefined && ev.payload !== null ? (
                            <div>
                              <button
                                className="btn btn-sm"
                                onClick={() =>
                                  setExpandedAuditId(isExpanded ? null : ev.id)
                                }
                                type="button"
                              >
                                {isExpanded ? 'Hide JSON' : 'Inspect JSON'}
                              </button>
                              {isExpanded && (
                                <pre className="code-block">
                                  {JSON.stringify(ev.payload, null, 2)}
                                </pre>
                              )}
                            </div>
                          ) : (
                            <span style={{ color: 'var(--ink-muted)', fontSize: 12 }}>—</span>
                          )}
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
