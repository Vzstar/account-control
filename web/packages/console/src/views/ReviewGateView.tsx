import { useEffect, useMemo, useState } from 'react';
import {
  AlertTriangle,
  Check,
  CheckCheck,
  ChevronLeft,
  ChevronRight,
  Eye,
  Plus,
  RefreshCw,
  Save,
  Trash2,
  X,
} from 'lucide-react';
import {
  TEMPLATE_IDS,
  type AccountVariant,
  type CardKind,
  type CardSpec,
  type TemplateId,
} from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import { Badge, VariantStatusBadge } from '../components/StatusBadge.js';

interface ReviewGateViewProps {
  queue: AccountVariant[];
  onRefresh: () => Promise<void>;
  onNotify: (tone: 'emerald' | 'rose' | 'amber', text: string) => void;
}

type QueueFilter = 'all' | 'flagged' | 'clean';

function isVariantFlagged(variant: AccountVariant): boolean {
  const complianceFailed = variant.compliance_report?.passed === false;
  const dedupFailed =
    variant.deduplication_report?.passed === false ||
    variant.deduplication_report?.retries_exhausted === true;
  const safeZoneFailed =
    variant.rendition?.safe_zone_ok === false ||
    variant.rendition?.overflow_detected === true;
  return complianceFailed || dedupFailed || safeZoneFailed;
}

function getPreviewUrls(variant: AccountVariant): string[] {
  if (variant.image_urls && variant.image_urls.length > 0) {
    return variant.image_urls;
  }
  if (variant.rendition?.image_urls && variant.rendition.image_urls.length > 0) {
    return variant.rendition.image_urls;
  }
  if (variant.rendition?.rendered_files && variant.rendition.rendered_files.length > 0) {
    return variant.rendition.rendered_files.map((file) => {
      const filename = file.path.split(/[\\/]/).pop() ?? `card-0${file.index + 1}.png`;
      return api.mediaUrl(variant.rendition!.id, filename);
    });
  }
  return [];
}

export function ReviewGateView({
  queue,
  onRefresh,
  onNotify,
}: ReviewGateViewProps) {
  const [filter, setFilter] = useState<QueueFilter>('all');
  const [activeId, setActiveId] = useState<string | null>(null);
  const [checkedIds, setCheckedIds] = useState<string[]>([]);
  const [slideIndex, setSlideIndex] = useState(0);
  const [showSafeZone, setShowSafeZone] = useState(false);

  // Editable fields for the active variant
  const [title, setTitle] = useState('');
  const [body, setBody] = useState('');
  const [hashtagsText, setHashtagsText] = useState('');
  const [templateId, setTemplateId] = useState<TemplateId>('checklist');
  const [aiDisclosure, setAiDisclosure] = useState(true);
  const [cards, setCards] = useState<CardSpec[]>([]);
  const [scheduledAfter, setScheduledAfter] = useState('');
  const [rejectReason, setRejectReason] = useState('');
  const [busyAction, setBusyAction] = useState<string | null>(null);

  const filteredQueue = useMemo(() => {
    if (filter === 'flagged') return queue.filter(isVariantFlagged);
    if (filter === 'clean') return queue.filter((v) => !isVariantFlagged(v));
    return queue;
  }, [queue, filter]);

  const activeVariant = useMemo(
    () =>
      filteredQueue.find((v) => v.id === activeId) ??
      filteredQueue[0] ??
      null,
    [filteredQueue, activeId]
  );

  useEffect(() => {
    if (!activeVariant) return;
    setActiveId(activeVariant.id);
    setSlideIndex(0);
    setTitle(activeVariant.title ?? '');
    setBody(activeVariant.body ?? '');
    setHashtagsText((activeVariant.hashtags ?? []).join(', '));
    setTemplateId(activeVariant.template_id ?? 'checklist');
    setAiDisclosure(activeVariant.ai_disclosure_enabled ?? true);
    setCards(
      (activeVariant.cards ?? []).map((c) => ({
        kind: c.kind,
        heading: c.heading,
        bullets: [...(c.bullets ?? [])],
        body: c.body ?? '',
        footer: c.footer ?? '',
        ...(c.image_path ? { image_path: c.image_path } : {}),
      }))
    );
    setRejectReason('');
  }, [activeVariant?.id, activeVariant?.updated_at, activeVariant?.rendition?.version]);

  const previewUrls = activeVariant ? getPreviewUrls(activeVariant) : [];
  const currentPreviewUrl = previewUrls[slideIndex] ?? previewUrls[0] ?? null;

  function toggleChecked(id: string) {
    setCheckedIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]
    );
  }

  function selectAllClean() {
    setCheckedIds(queue.filter((v) => !isVariantFlagged(v)).map((v) => v.id));
  }

  function updateCardField<K extends keyof CardSpec>(
    index: number,
    key: K,
    value: CardSpec[K]
  ) {
    setCards((prev) =>
      prev.map((card, i) => (i === index ? { ...card, [key]: value } : card))
    );
  }

  function addCard() {
    setCards((prev) => [
      ...prev,
      {
        kind: prev.length === 0 ? 'cover' : 'body',
        heading: '',
        bullets: [],
        body: '',
        footer: '',
      },
    ]);
  }

  function removeCard(index: number) {
    setCards((prev) => prev.filter((_, i) => i !== index));
  }

  async function handleSaveAndRerender(e: React.FormEvent) {
    e.preventDefault();
    if (!activeVariant) return;
    setBusyAction('save');
    try {
      const parsedTags = hashtagsText
        .split(/[,，\s]+/)
        .map((t) => t.replace(/^#/, '').trim())
        .filter(Boolean);

      await api.updateVariant(activeVariant.id, {
        title: title.trim(),
        body,
        hashtags: parsedTags,
        template_id: templateId,
        ai_disclosure_enabled: aiDisclosure,
        cards,
      });
      await onRefresh();
      onNotify(
        'emerald',
        'Variant updated, 3:4 cards re-rendered, and Compliance/Deduplication gates re-evaluated.'
      );
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleApproveSingle() {
    if (!activeVariant) return;
    setBusyAction('approve');
    try {
      await api.approveVariant(
        activeVariant.id,
        scheduledAfter ? { scheduled_after: new Date(scheduledAfter).toISOString() } : undefined
      );
      setCheckedIds((prev) => prev.filter((id) => id !== activeVariant.id));
      await onRefresh();
      onNotify(
        'emerald',
        `Approved "${activeVariant.title}" and enqueued jittered Draft Delivery.`
      );
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleRejectSingle() {
    if (!activeVariant) return;
    setBusyAction('reject');
    try {
      await api.rejectVariant(activeVariant.id, {
        ...(rejectReason.trim() ? { reason: rejectReason.trim() } : {}),
      });
      setCheckedIds((prev) => prev.filter((id) => id !== activeVariant.id));
      await onRefresh();
      onNotify('amber', `Rejected variant "${activeVariant.title}".`);
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleBatchApprove() {
    const validIds = checkedIds.filter((id) => queue.some((v) => v.id === id));
    if (validIds.length === 0) return;
    setBusyAction('batch-approve');
    let okCount = 0;
    const errors: string[] = [];
    for (const id of validIds) {
      try {
        await api.approveVariant(id);
        okCount += 1;
      } catch (err) {
        errors.push(`${id}: ${formatError(err)}`);
      }
    }
    setCheckedIds([]);
    await onRefresh();
    setBusyAction(null);
    if (errors.length === 0) {
      onNotify('emerald', `Batch-approved ${okCount} Account Variant(s) into Draft Delivery queue.`);
    } else {
      onNotify(
        'amber',
        `Approved ${okCount}/${validIds.length}; failures: ${errors.join(' | ')}`
      );
    }
  }

  const flaggedCount = queue.filter(isVariantFlagged).length;
  const cleanCount = queue.length - flaggedCount;

  return (
    <div className="stack">
      <div className="panel row-between" style={{ padding: '12px 16px' }}>
        <div className="row">
          <div className="tab-bar" style={{ marginBottom: 0 }}>
            <button
              className={`tab-btn ${filter === 'all' ? 'active' : ''}`}
              onClick={() => setFilter('all')}
              type="button"
            >
              All ({queue.length})
            </button>
            <button
              className={`tab-btn ${filter === 'flagged' ? 'active' : ''}`}
              onClick={() => setFilter('flagged')}
              type="button"
            >
              Red-Flagged ({flaggedCount})
            </button>
            <button
              className={`tab-btn ${filter === 'clean' ? 'active' : ''}`}
              onClick={() => setFilter('clean')}
              type="button"
            >
              Clean ({cleanCount})
            </button>
          </div>
        </div>

        <div className="row">
          <button
            className="btn btn-sm"
            disabled={cleanCount === 0}
            onClick={selectAllClean}
            type="button"
          >
            Select All Clean ({cleanCount})
          </button>
          <button
            className="btn btn-sm btn-emerald"
            disabled={checkedIds.length === 0 || busyAction !== null}
            onClick={() => void handleBatchApprove()}
            type="button"
          >
            <CheckCheck size={14} />
            Batch Approve ({checkedIds.length})
          </button>
          <button className="btn btn-sm" onClick={() => void onRefresh()} type="button">
            <RefreshCw size={13} />
            Refresh
          </button>
        </div>
      </div>

      {filteredQueue.length === 0 ? (
        <div className="panel empty-state">
          No Account Variants currently awaiting Human Review Gate in this filter.
        </div>
      ) : (
        <div className="grid-sidebar" style={{ gridTemplateColumns: '320px minmax(0, 1fr)' }}>
          <div className="stack" style={{ gap: 10 }}>
            {filteredQueue.map((variant) => {
              const flagged = isVariantFlagged(variant);
              const isSelected = activeVariant?.id === variant.id;
              const isChecked = checkedIds.includes(variant.id);
              return (
                <div
                  key={variant.id}
                  className={`queue-item ${isSelected ? 'selected' : ''} ${
                    flagged ? 'flagged' : ''
                  }`}
                  onClick={() => setActiveId(variant.id)}
                >
                  <div className="row-between">
                    <label
                      className="checkbox-row"
                      onClick={(e) => e.stopPropagation()}
                      style={{ fontWeight: 700, fontSize: 12 }}
                    >
                      <input
                        type="checkbox"
                        checked={isChecked}
                        onChange={() => toggleChecked(variant.id)}
                      />
                      <span>{variant.account_display_name ?? variant.account_id}</span>
                    </label>
                    <Badge tone="slate">{variant.template_id}</Badge>
                  </div>
                  <div style={{ fontWeight: 700, fontSize: 13 }}>
                    {variant.title || '(Untitled variant)'}
                  </div>
                  <div className="row" style={{ gap: 6 }}>
                    {variant.compliance_report && (
                      <Badge tone={variant.compliance_report.passed ? 'emerald' : 'rose'}>
                        Compliance: {variant.compliance_report.passed ? 'OK' : 'FAIL'}
                      </Badge>
                    )}
                    {variant.deduplication_report && (
                      <Badge
                        tone={
                          variant.deduplication_report.passed &&
                          !variant.deduplication_report.retries_exhausted
                            ? 'emerald'
                            : 'rose'
                        }
                      >
                        Dedup:{' '}
                        {variant.deduplication_report.retries_exhausted
                          ? 'RETRIES EXHAUSTED'
                          : variant.deduplication_report.passed
                            ? 'OK'
                            : 'FLAG'}
                      </Badge>
                    )}
                  </div>
                </div>
              );
            })}
          </div>

          {activeVariant && (
            <div className="stack">
              {/* Red-flag banner when retries exhausted or gate failed */}
              {isVariantFlagged(activeVariant) && (
                <div className="banner banner-rose">
                  <div className="row">
                    <AlertTriangle size={16} />
                    <div>
                      <strong>Gate Alert — Operator Judgment Required:</strong>{' '}
                      {activeVariant.deduplication_report?.retries_exhausted
                        ? 'Automated differentiation retries (2/2) exhausted. Inspect similarity metrics below and edit copy or template before approving.'
                        : 'One or more Compliance, Deduplication, or Safe-Zone checks failed. Edit inline and re-render to resolve.'}
                    </div>
                  </div>
                </div>
              )}

              {/* Gate Reports + 3:4 Card Preview */}
              <div className="panel grid-2" style={{ gridTemplateColumns: '360px minmax(0, 1fr)' }}>
                <div className="stack" style={{ alignItems: 'center' }}>
                  <div className="row-between" style={{ width: '100%' }}>
                    <strong>
                      3:4 Platform Rendition ({previewUrls.length} card
                      {previewUrls.length === 1 ? '' : 's'})
                    </strong>
                    <button
                      className={`btn btn-sm ${showSafeZone ? 'btn-primary' : ''}`}
                      onClick={() => setShowSafeZone((v) => !v)}
                      type="button"
                    >
                      <Eye size={13} />
                      Safe Zone
                    </button>
                  </div>

                  <div className="preview-frame">
                    {currentPreviewUrl ? (
                      <img
                        src={currentPreviewUrl}
                        alt={`Rendered Xiaohongshu card ${slideIndex + 1}`}
                      />
                    ) : (
                      <div
                        style={{
                          height: '100%',
                          display: 'flex',
                          alignItems: 'center',
                          justifyContent: 'center',
                          color: '#94a3b8',
                          padding: 20,
                          textAlign: 'center',
                        }}
                      >
                        No rendered PNG preview URL available yet. Save &amp; re-render to
                        generate cards.
                      </div>
                    )}
                    {showSafeZone && (
                      <div className="safe-zone-overlay">
                        <div className="sz-top" />
                        <div className="sz-bottom" />
                        <div className="sz-left" />
                        <div className="sz-right" />
                        <div className="sz-box" />
                      </div>
                    )}
                  </div>

                  {previewUrls.length > 1 && (
                    <div className="row">
                      <button
                        className="btn btn-sm"
                        disabled={slideIndex <= 0}
                        onClick={() => setSlideIndex((i) => Math.max(0, i - 1))}
                        type="button"
                      >
                        <ChevronLeft size={14} />
                      </button>
                      <span className="mono" style={{ fontSize: 12 }}>
                        {String(slideIndex + 1).padStart(2, '0')} /{' '}
                        {String(previewUrls.length).padStart(2, '0')}
                      </span>
                      <button
                        className="btn btn-sm"
                        disabled={slideIndex >= previewUrls.length - 1}
                        onClick={() =>
                          setSlideIndex((i) => Math.min(previewUrls.length - 1, i + 1))
                        }
                        type="button"
                      >
                        <ChevronRight size={14} />
                      </button>
                    </div>
                  )}
                </div>

                <div className="stack">
                  <div className="row-between">
                    <div>
                      <h2 className="panel-title">
                        {activeVariant.account_display_name ?? activeVariant.account_id}
                      </h2>
                      <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                        Variant {activeVariant.id}
                        {activeVariant.rendition
                          ? ` · Rendition v${activeVariant.rendition.version}`
                          : ''}
                      </div>
                    </div>
                    <VariantStatusBadge status={activeVariant.status} />
                  </div>

                  {/* Compliance Gate Report */}
                  <div
                    className="stack"
                    style={{
                      padding: 12,
                      borderRadius: 8,
                      border: `1px solid ${
                        activeVariant.compliance_report?.passed === false
                          ? '#fecaca'
                          : 'var(--border-subtle)'
                      }`,
                      background:
                        activeVariant.compliance_report?.passed === false
                          ? 'var(--rose-soft)'
                          : 'var(--bg-subtle)',
                      gap: 8,
                    }}
                  >
                    <div className="row-between">
                      <strong>Compliance Gate</strong>
                      <div className="row" style={{ gap: 6 }}>
                        <Badge
                          tone={
                            activeVariant.ai_disclosure_enabled ? 'emerald' : 'rose'
                          }
                        >
                          AI Disclosure:{' '}
                          {activeVariant.ai_disclosure_enabled ? 'ON' : 'OFF'}
                        </Badge>
                        {activeVariant.compliance_report && (
                          <Badge
                            tone={
                              activeVariant.compliance_report.passed ? 'emerald' : 'rose'
                            }
                          >
                            {activeVariant.compliance_report.passed ? 'PASSED' : 'VIOLATIONS'}
                          </Badge>
                        )}
                      </div>
                    </div>

                    {activeVariant.compliance_report?.violations &&
                    activeVariant.compliance_report.violations.length > 0 ? (
                      <ul style={{ margin: 0, paddingLeft: 18, fontSize: 12, color: '#991b1b' }}>
                        {activeVariant.compliance_report.violations.map((v, idx) => (
                          <li key={idx}>
                            {v.field ? <span className="mono">[{v.field}] </span> : null}
                            {v.matched ? <strong>&ldquo;{v.matched}&rdquo; </strong> : null}
                            {v.message}
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <div style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                        No prohibited terms or platform limit violations detected.
                      </div>
                    )}
                  </div>

                  {/* Deduplication Gate Report */}
                  <div
                    className="stack"
                    style={{
                      padding: 12,
                      borderRadius: 8,
                      border: `1px solid ${
                        activeVariant.deduplication_report?.passed === false
                          ? '#fecaca'
                          : 'var(--border-subtle)'
                      }`,
                      background:
                        activeVariant.deduplication_report?.passed === false
                          ? 'var(--rose-soft)'
                          : 'var(--bg-subtle)',
                      gap: 8,
                    }}
                  >
                    <div className="row-between">
                      <strong>Deduplication Gate</strong>
                      {activeVariant.deduplication_report && (
                        <Badge
                          tone={
                            activeVariant.deduplication_report.passed &&
                            !activeVariant.deduplication_report.retries_exhausted
                              ? 'emerald'
                              : 'rose'
                          }
                        >
                          {activeVariant.deduplication_report.retries_exhausted
                            ? 'RETRIES EXHAUSTED'
                            : activeVariant.deduplication_report.passed
                              ? 'PASSED'
                              : 'HIGH SIMILARITY'}
                        </Badge>
                      )}
                    </div>

                    <div className="metric-grid">
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">Sibling Cosine</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.max_sibling_similarity !==
                          undefined
                            ? activeVariant.deduplication_report.max_sibling_similarity.toFixed(3)
                            : '—'}
                        </div>
                      </div>
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">30d History Cosine</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.max_history_similarity !==
                          undefined
                            ? activeVariant.deduplication_report.max_history_similarity.toFixed(3)
                            : '—'}
                        </div>
                      </div>
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">Min pHash Dist</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.min_phash_distance ?? '—'}
                        </div>
                      </div>
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">Auto-Retries</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.retry_count ??
                            activeVariant.retry_count ??
                            0}
                          /2
                        </div>
                      </div>
                    </div>

                    {activeVariant.deduplication_report?.reason && (
                      <div style={{ fontSize: 12, color: '#991b1b' }}>
                        {activeVariant.deduplication_report.reason}
                      </div>
                    )}
                  </div>

                  {/* Decision Bar */}
                  <div
                    className="stack"
                    style={{
                      padding: 12,
                      borderRadius: 8,
                      border: '1px solid var(--border-subtle)',
                      gap: 10,
                    }}
                  >
                    <div className="row-between">
                      <div className="field" style={{ flex: 1, minWidth: 190 }}>
                        <label htmlFor="sched-after">Optional Schedule After</label>
                        <input
                          id="sched-after"
                          type="datetime-local"
                          className="input mono"
                          value={scheduledAfter}
                          onChange={(e) => setScheduledAfter(e.target.value)}
                        />
                      </div>
                      <button
                        className="btn btn-emerald"
                        style={{ marginTop: 18 }}
                        disabled={busyAction !== null}
                        onClick={() => void handleApproveSingle()}
                        type="button"
                      >
                        <Check size={15} />
                        Approve for Draft Delivery
                      </button>
                    </div>

                    <div className="row">
                      <input
                        className="input"
                        style={{ flex: 1 }}
                        placeholder="Optional rejection reason..."
                        value={rejectReason}
                        onChange={(e) => setRejectReason(e.target.value)}
                      />
                      <button
                        className="btn btn-danger"
                        disabled={busyAction !== null}
                        onClick={() => void handleRejectSingle()}
                        type="button"
                      >
                        <X size={15} />
                        Reject Variant
                      </button>
                    </div>
                  </div>
                </div>
              </div>

              {/* Inline Edit + Immediate Re-Render & Re-Gate Form */}
              <form className="panel stack" onSubmit={handleSaveAndRerender}>
                <div className="row-between">
                  <div>
                    <h3 className="panel-title">Inline Edit &amp; Immediate Re-Render</h3>
                    <p className="panel-subtitle">
                      Calls PATCH /api/v1/variants/{'{id}'} to re-render 3:4 PNGs and re-run
                      Compliance &amp; Deduplication gates immediately.
                    </p>
                  </div>
                  <button
                    className="btn btn-primary"
                    disabled={busyAction !== null}
                    type="submit"
                  >
                    <Save size={14} />
                    {busyAction === 'save' ? 'Re-rendering...' : 'Save, Re-render & Re-gate'}
                  </button>
                </div>

                <div className="grid-2">
                  <div className="field">
                    <label htmlFor="v-title">
                      <span>Xiaohongshu Title</span>
                      <span
                        className="mono"
                        style={{ color: title.length > 20 ? 'var(--rose)' : 'var(--ink-muted)' }}
                      >
                        {title.length} / 20
                      </span>
                    </label>
                    <input
                      id="v-title"
                      className="input"
                      value={title}
                      onChange={(e) => setTitle(e.target.value)}
                    />
                  </div>

                  <div className="grid-2" style={{ gap: 10 }}>
                    <div className="field">
                      <label htmlFor="v-tpl">Card Template</label>
                      <select
                        id="v-tpl"
                        className="select"
                        value={templateId}
                        onChange={(e) => setTemplateId(e.target.value as TemplateId)}
                      >
                        {TEMPLATE_IDS.map((t) => (
                          <option key={t} value={t}>
                            {t}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div className="field">
                      <label htmlFor="v-tags">Hashtags (comma separated)</label>
                      <input
                        id="v-tags"
                        className="input"
                        value={hashtagsText}
                        onChange={(e) => setHashtagsText(e.target.value)}
                      />
                    </div>
                  </div>
                </div>

                <div className="field">
                  <label htmlFor="v-body">
                    <span>Body Copy</span>
                    <span
                      className="mono"
                      style={{ color: body.length > 1000 ? 'var(--rose)' : 'var(--ink-muted)' }}
                    >
                      {body.length} / 1000
                    </span>
                  </label>
                  <textarea
                    id="v-body"
                    className="textarea"
                    style={{ minHeight: 96 }}
                    value={body}
                    onChange={(e) => setBody(e.target.value)}
                  />
                </div>

                <label className="checkbox-row">
                  <input
                    type="checkbox"
                    checked={aiDisclosure}
                    onChange={(e) => setAiDisclosure(e.target.checked)}
                  />
                  <span>
                    Enable mandatory Xiaohongshu AI-generated content disclosure (ADR-0002 default:
                    ON)
                  </span>
                </label>

                <div className="stack" style={{ gap: 12 }}>
                  <div className="row-between">
                    <strong>Structured 3:4 Cards ({cards.length})</strong>
                    <button className="btn btn-sm" onClick={addCard} type="button">
                      <Plus size={13} />
                      Add Card
                    </button>
                  </div>

                  {cards.map((card, idx) => (
                    <div
                      key={idx}
                      className="stack"
                      style={{
                        padding: 12,
                        borderRadius: 8,
                        border: '1px solid var(--border-subtle)',
                        background: 'var(--bg-subtle)',
                        gap: 10,
                      }}
                    >
                      <div className="row-between">
                        <div className="row">
                          <span className="mono" style={{ fontWeight: 700 }}>
                            Card {String(idx + 1).padStart(2, '0')}
                          </span>
                          <select
                            className="select"
                            style={{ width: 110, padding: '4px 8px' }}
                            value={card.kind}
                            onChange={(e) =>
                              updateCardField(idx, 'kind', e.target.value as CardKind)
                            }
                          >
                            <option value="cover">cover</option>
                            <option value="body">body</option>
                          </select>
                        </div>
                        <button
                          className="btn btn-sm btn-danger"
                          disabled={cards.length <= 1}
                          onClick={() => removeCard(idx)}
                          type="button"
                        >
                          <Trash2 size={12} />
                          Remove
                        </button>
                      </div>

                      <div className="grid-2" style={{ gap: 10 }}>
                        <div className="field">
                          <label>Heading</label>
                          <input
                            className="input"
                            value={card.heading}
                            onChange={(e) => updateCardField(idx, 'heading', e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label>Optional Local Image Path</label>
                          <input
                            className="input mono"
                            placeholder="Optional photo / text-free illustration path"
                            value={card.image_path ?? ''}
                            onChange={(e) =>
                              updateCardField(
                                idx,
                                'image_path',
                                e.target.value.trim() ? e.target.value : null
                              )
                            }
                          />
                        </div>
                      </div>

                      <div className="grid-2" style={{ gap: 10 }}>
                        <div className="field">
                          <label>Bullets (one per line)</label>
                          <textarea
                            className="textarea"
                            style={{ minHeight: 72 }}
                            value={(card.bullets ?? []).join('\n')}
                            onChange={(e) =>
                              updateCardField(
                                idx,
                                'bullets',
                                e.target.value
                                  .split(/\r?\n/)
                                  .filter((line) => line.length > 0)
                              )
                            }
                          />
                        </div>
                        <div className="stack" style={{ gap: 8 }}>
                          <div className="field">
                            <label>Card Body</label>
                            <input
                              className="input"
                              value={card.body}
                              onChange={(e) => updateCardField(idx, 'body', e.target.value)}
                            />
                          </div>
                          <div className="field">
                            <label>Footer</label>
                            <input
                              className="input"
                              value={card.footer}
                              onChange={(e) => updateCardField(idx, 'footer', e.target.value)}
                            />
                          </div>
                        </div>
                      </div>
                    </div>
                  ))}
                </div>
              </form>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
