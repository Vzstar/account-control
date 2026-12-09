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
} from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import { Badge, DeliveryStatusBadge } from '../components/StatusBadge.js';
import {
  RECONCILE_RESOLUTIONS,
  RECONCILE_RESOLUTION_LABELS,
  formatRuleCategory,
  formatSeverity,
  type ReconcileResolution,
} from '../i18n/labels.js';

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

  const [reconcilingId, setReconcilingId] = useState<string | null>(null);
  const [reconcileMode, setReconcileMode] = useState<ReconcileResolution>('probe');
  const [reconcileDraftId, setReconcileDraftId] = useState('');
  const [reconcileNote, setReconcileNote] = useState('');

  const [editableRules, setEditableRules] = useState<ProhibitedRule[]>(complianceRules);
  const [newPattern, setNewPattern] = useState('');
  const [newIsRegex, setNewIsRegex] = useState(false);
  const [newCategory, setNewCategory] = useState('xiaohongshu');
  const [newDescription, setNewDescription] = useState('');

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
      onNotify('amber', '请输入违禁词或正则表达式。');
      return;
    }
    if (newIsRegex) {
      try {
        new RegExp(pattern);
      } catch (err) {
        onNotify(
          'rose',
          `正则表达式语法无效：${err instanceof Error ? err.message : String(err)}`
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
            `规则「${rule.pattern}」的正则表达式语法无效：${err instanceof Error ? err.message : String(err)}`
          );
          return;
        }
      }
    }
    await runAction('save-rules', async () => {
      await api.putComplianceRules(editableRules);
      await onRefresh();
      onNotify('emerald', `已保存 ${editableRules.length} 条本地合规门禁规则。`);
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
      onNotify('emerald', `已完成交付单 ${deliveryId} 的对账核验。`);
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
            草稿交付（{deliveries.length}）
          </button>
          <button
            className={`tab-btn ${subTab === 'rules' ? 'active' : ''}`}
            onClick={() => setSubTab('rules')}
            type="button"
          >
            违禁词规则（{editableRules.length}）
          </button>
          <button
            className={`tab-btn ${subTab === 'audit' ? 'active' : ''}`}
            onClick={() => setSubTab('audit')}
            type="button"
          >
            审计日志（{auditEvents.length}）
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
                  onNotify('emerald', '已手动触发一次调度巡检。');
                })
              }
              type="button"
            >
              <Play size={13} />
              手动触发调度
            </button>
          )}
          <button className="btn btn-sm" onClick={() => void onRefresh()} type="button">
            <RefreshCw size={13} />
            刷新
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
                全部（{deliveries.length}）
              </button>
              <button
                className={`tab-btn ${deliveryFilter === 'attention' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('attention')}
                type="button"
              >
                需重点处理（{attentionCount}）
              </button>
              <button
                className={`tab-btn ${deliveryFilter === 'active' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('active')}
                type="button"
              >
                排期 / 执行中
              </button>
              <button
                className={`tab-btn ${deliveryFilter === 'delivered' ? 'active' : ''}`}
                onClick={() => setDeliveryFilter('delivered')}
                type="button"
              >
                已存草稿
              </button>
            </div>
            <span style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
              第一阶段严格止步于小红书草稿箱，绝不自动公开发布。
            </span>
          </div>

          {reconcilingId && (
            <div className="panel stack" style={{ borderColor: '#fecaca', background: '#fffafb' }}>
              <div className="row-between">
                <div>
                  <h3 className="panel-title">
                    交付对账核验 · <span className="mono">{reconcilingId}</span>
                  </h3>
                  <p className="panel-subtitle">
                    重新探测小红书远端草稿箱，或按人工核查结果确认最终状态，避免重复创建草稿。
                  </p>
                </div>
                <button
                  className="btn btn-sm"
                  onClick={() => setReconcilingId(null)}
                  type="button"
                >
                  关闭
                </button>
              </div>

              <div className="grid-2">
                <div className="field">
                  <label htmlFor="rec-mode">核验处理方式</label>
                  <select
                    id="rec-mode"
                    className="select"
                    value={reconcileMode}
                    onChange={(e) =>
                      setReconcileMode(e.target.value as ReconcileResolution)
                    }
                  >
                    {RECONCILE_RESOLUTIONS.map((res) => (
                      <option key={res} value={res}>
                        {RECONCILE_RESOLUTION_LABELS[res]}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="field">
                  <label htmlFor="rec-draft">远端草稿 ID（选填，人工确认已存草稿时填写）</label>
                  <input
                    id="rec-draft"
                    className="input mono"
                    placeholder="例如：xhs_draft_..."
                    value={reconcileDraftId}
                    onChange={(e) => setReconcileDraftId(e.target.value)}
                  />
                </div>
              </div>

              <div className="row">
                <input
                  className="input"
                  style={{ flex: 1 }}
                  placeholder="选填人工核验备注..."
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
                  执行对账核验
                </button>
              </div>
            </div>
          )}

          <div className="panel">
            {filteredDeliveries.length === 0 ? (
              <div className="empty-state">当前筛选条件下暂无草稿交付记录。</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>幂等键与账号</th>
                      <th>状态</th>
                      <th>远端草稿 ID</th>
                      <th>计划执行时间</th>
                      <th>尝试次数</th>
                      <th>最近错误</th>
                      <th>对账操作</th>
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
                                人工对账
                              </button>
                            ) : (
                              <button
                                className="btn btn-sm"
                                disabled={busyKey !== null}
                                onClick={() =>
                                  runAction(`reconcile-quick-${d.id}`, async () => {
                                    await api.reconcileDelivery(d.id, { resolution: 'probe' });
                                    await onRefresh();
                                    onNotify('emerald', `已重新探测交付单 ${d.id} 的远端草稿状态。`);
                                  })
                                }
                                type="button"
                              >
                                重新探测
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
              <h2 className="panel-title">新增违禁词规则</h2>
              <p className="panel-subtitle">
                由本地 Rust 合规门禁在进入人工审核台前自动执行拦截校验。
              </p>
            </div>

            <div className="field">
              <label htmlFor="r-pat">违禁词或正则表达式</label>
              <input
                id="r-pat"
                className="input mono"
                placeholder="例如：全网第一 或 绝对(有效|保底)"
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
              <span>按正则表达式匹配</span>
            </label>

            <div className="field">
              <label htmlFor="r-cat">规则分类</label>
              <input
                id="r-cat"
                className="input"
                placeholder="例如：xiaohongshu / 广告法"
                value={newCategory}
                onChange={(e) => setNewCategory(e.target.value)}
              />
            </div>

            <div className="field">
              <label htmlFor="r-desc">规则说明（选填）</label>
              <input
                id="r-desc"
                className="input"
                placeholder="例如：广告法极限用语限制"
                value={newDescription}
                onChange={(e) => setNewDescription(e.target.value)}
              />
            </div>

            <button className="btn btn-primary" type="submit">
              <Plus size={14} />
              加入待保存列表
            </button>
          </form>

          <div className="panel stack">
            <div className="panel-header" style={{ marginBottom: 0 }}>
              <div>
                <h2 className="panel-title">本地违禁词规则集</h2>
                <p className="panel-subtitle">
                  修改后请点击「保存规则集」，同步持久化至本地合规门禁。
                </p>
              </div>
              <button
                className="btn btn-accent"
                disabled={busyKey === 'save-rules'}
                onClick={() => void handleSaveRules()}
                type="button"
              >
                <Save size={14} />
                {busyKey === 'save-rules' ? '保存中...' : '保存规则集'}
              </button>
            </div>

            {editableRules.length === 0 ? (
              <div className="empty-state">暂未配置本地违禁词规则。</div>
            ) : (
              <div className="table-wrap">
                <table>
                  <thead>
                    <tr>
                      <th>匹配模式</th>
                      <th>类型</th>
                      <th>分类</th>
                      <th>说明</th>
                      <th>操作</th>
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
                            {rule.is_regex ? '正则' : '精确词'}
                          </Badge>
                        </td>
                        <td>{formatRuleCategory(rule.category)}</td>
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
                            移除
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
              <h2 className="panel-title">全链路审计日志</h2>
              <p className="panel-subtitle">
                按时间倒序记录执行轨迹、账号熔断触发、探针巡检、交付对账与外发告警事件。
              </p>
            </div>
            <div className="row" style={{ minWidth: 280 }}>
              <Search size={14} color="var(--ink-muted)" />
              <input
                className="input"
                placeholder="按事件类型、账号 ID 或日志摘要筛选..."
                value={auditQuery}
                onChange={(e) => setAuditQuery(e.target.value)}
              />
            </div>
          </div>

          {filteredAuditEvents.length === 0 ? (
            <div className="empty-state">暂无审计日志记录。</div>
          ) : (
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>时间</th>
                    <th>级别 / 事件类型</th>
                    <th>关联账号 / 实体</th>
                    <th>事件摘要</th>
                    <th>详情载荷</th>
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
                          <div className="row" style={{ gap: 6 }}>
                            {ev.severity && (
                              <Badge tone={tone}>{formatSeverity(ev.severity)}</Badge>
                            )}
                            <span className="mono" style={{ fontSize: 12 }}>
                              {ev.event_type}
                            </span>
                          </div>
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
                                {isExpanded ? '收起 JSON' : '查看 JSON'}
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
