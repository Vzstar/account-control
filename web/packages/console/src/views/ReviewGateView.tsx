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
import {
  CARD_KIND_LABELS,
  TEMPLATE_LABELS,
  formatDedupScope,
} from '../i18n/labels.js';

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
    return variant.image_urls.map((url) => api.resolveImageUrl(url));
  }
  if (variant.rendition?.image_urls && variant.rendition.image_urls.length > 0) {
    return variant.rendition.image_urls.map((url) => api.resolveImageUrl(url));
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
        '变体已保存，3:4 卡片已重新渲染并完成合规与去重门禁复检。'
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
        `已放行「${activeVariant.title}」，已加入错峰草稿交付队列。`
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
      onNotify('amber', `已驳回变体「${activeVariant.title}」。`);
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
      onNotify('emerald', `已批量放行 ${okCount} 条账号变体并加入草稿交付队列。`);
    } else {
      onNotify(
        'amber',
        `已放行 ${okCount}/${validIds.length} 条；失败项：${errors.join(' | ')}`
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
              全部（{queue.length}）
            </button>
            <button
              className={`tab-btn ${filter === 'flagged' ? 'active' : ''}`}
              onClick={() => setFilter('flagged')}
              type="button"
            >
              异常标红（{flaggedCount}）
            </button>
            <button
              className={`tab-btn ${filter === 'clean' ? 'active' : ''}`}
              onClick={() => setFilter('clean')}
              type="button"
            >
              校验通过（{cleanCount}）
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
            全选通过项（{cleanCount}）
          </button>
          <button
            className="btn btn-sm btn-emerald"
            disabled={checkedIds.length === 0 || busyAction !== null}
            onClick={() => void handleBatchApprove()}
            type="button"
          >
            <CheckCheck size={14} />
            批量放行（{checkedIds.length}）
          </button>
          <button className="btn btn-sm" onClick={() => void onRefresh()} type="button">
            <RefreshCw size={13} />
            刷新
          </button>
        </div>
      </div>

      {filteredQueue.length === 0 ? (
        <div className="panel empty-state">
          当前筛选条件下暂无待人工审核的账号变体。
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
                    <Badge tone="slate">{TEMPLATE_LABELS[variant.template_id]}</Badge>
                  </div>
                  <div style={{ fontWeight: 700, fontSize: 13 }}>
                    {variant.title || '（未命名变体）'}
                  </div>
                  <div className="row" style={{ gap: 6 }}>
                    {variant.compliance_report && (
                      <Badge tone={variant.compliance_report.passed ? 'emerald' : 'rose'}>
                        合规：{variant.compliance_report.passed ? '通过' : '未通过'}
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
                        去重：
                        {variant.deduplication_report.retries_exhausted
                          ? '重试耗尽'
                          : variant.deduplication_report.passed
                            ? '通过'
                            : '告警'}
                      </Badge>
                    )}
                  </div>
                </div>
              );
            })}
          </div>

          {activeVariant && (
            <div className="stack">
              {isVariantFlagged(activeVariant) && (
                <div className="banner banner-rose">
                  <div className="row">
                    <AlertTriangle size={16} />
                    <div>
                      <strong>门禁告警 —— 需人工复核：</strong>
                      {activeVariant.deduplication_report?.retries_exhausted
                        ? '自动差异化改写重试（2/2）已耗尽。请查看下方相似度指标，修改文案或切换模板后重新渲染再决定是否放行。'
                        : '存在未通过的合规、去重或安全区校验项。请在线修改并重新渲染以消除告警。'}
                    </div>
                  </div>
                </div>
              )}

              <div className="panel grid-2" style={{ gridTemplateColumns: '360px minmax(0, 1fr)' }}>
                <div className="stack" style={{ alignItems: 'center' }}>
                  <div className="row-between" style={{ width: '100%' }}>
                    <strong>3:4 卡片预览（共 {previewUrls.length} 张）</strong>
                    <button
                      className={`btn btn-sm ${showSafeZone ? 'btn-primary' : ''}`}
                      onClick={() => setShowSafeZone((v) => !v)}
                      type="button"
                    >
                      <Eye size={13} />
                      安全区参考线
                    </button>
                  </div>

                  <div className="preview-frame">
                    {currentPreviewUrl ? (
                      <img
                        src={currentPreviewUrl}
                        alt={`小红书图文卡片预览第 ${slideIndex + 1} 张`}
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
                        暂无已渲染的 PNG 预览图，请点击「保存并重渲染复检」生成卡片。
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
                        aria-label="上一张卡片"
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
                        aria-label="下一张卡片"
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
                        变体 ID：{activeVariant.id}
                        {activeVariant.rendition
                          ? ` · 渲染版本 v${activeVariant.rendition.version}`
                          : ''}
                      </div>
                    </div>
                    <VariantStatusBadge status={activeVariant.status} />
                  </div>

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
                      <strong>合规门禁</strong>
                      <div className="row" style={{ gap: 6 }}>
                        <Badge
                          tone={
                            activeVariant.ai_disclosure_enabled ? 'emerald' : 'rose'
                          }
                        >
                          AI 声明：{activeVariant.ai_disclosure_enabled ? '已开启' : '未开启'}
                        </Badge>
                        {activeVariant.compliance_report && (
                          <Badge
                            tone={
                              activeVariant.compliance_report.passed ? 'emerald' : 'rose'
                            }
                          >
                            {activeVariant.compliance_report.passed ? '通过' : '存在违规'}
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
                            {v.matched ? <strong>「{v.matched}」</strong> : null}
                            {v.message}
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <div style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                        未检测到违禁词或平台字数规范违规。
                      </div>
                    )}
                  </div>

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
                      <strong>去重门禁</strong>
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
                            ? '重试耗尽'
                            : activeVariant.deduplication_report.passed
                              ? '通过'
                              : '相似度过高'}
                        </Badge>
                      )}
                    </div>

                    <div className="metric-grid">
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">同批余弦相似度</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.max_sibling_similarity !==
                          undefined
                            ? activeVariant.deduplication_report.max_sibling_similarity.toFixed(3)
                            : '—'}
                        </div>
                      </div>
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">30天历史余弦</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.max_history_similarity !==
                          undefined
                            ? activeVariant.deduplication_report.max_history_similarity.toFixed(3)
                            : '—'}
                        </div>
                      </div>
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">最小 pHash 距离</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.min_phash_distance ?? '—'}
                        </div>
                      </div>
                      <div className="metric-card" style={{ background: '#ffffff' }}>
                        <div className="metric-label">自动改写重试</div>
                        <div className="metric-value mono">
                          {activeVariant.deduplication_report?.retry_count ??
                            activeVariant.retry_count ??
                            0}
                          /2
                        </div>
                      </div>
                    </div>

                    {activeVariant.deduplication_report?.matches &&
                      activeVariant.deduplication_report.matches.length > 0 && (
                        <div className="stack" style={{ gap: 4, fontSize: 12 }}>
                          {activeVariant.deduplication_report.matches.map((m, idx) => (
                            <div key={`${m.target_id}-${idx}`} className="row" style={{ gap: 6 }}>
                              <Badge tone="slate">{formatDedupScope(m.scope)}</Badge>
                              <span className="mono">{m.target_id}</span>
                              <span style={{ color: 'var(--ink-secondary)' }}>
                                文本相似度 {m.text_similarity.toFixed(3)}
                                {m.min_phash_distance !== undefined && m.min_phash_distance !== null
                                  ? ` · 最小 pHash 距离 ${m.min_phash_distance}`
                                  : ''}
                              </span>
                            </div>
                          ))}
                        </div>
                      )}

                    {activeVariant.deduplication_report?.reason && (
                      <div style={{ fontSize: 12, color: '#991b1b' }}>
                        {activeVariant.deduplication_report.reason}
                      </div>
                    )}
                  </div>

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
                        <label htmlFor="sched-after">定时交付时间（选填）</label>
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
                        放行并加入草稿队列
                      </button>
                    </div>

                    <div className="row">
                      <input
                        className="input"
                        style={{ flex: 1 }}
                        placeholder="选填驳回原因..."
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
                        驳回变体
                      </button>
                    </div>
                  </div>
                </div>
              </div>

              <form className="panel stack" onSubmit={handleSaveAndRerender}>
                <div className="row-between">
                  <div>
                    <h3 className="panel-title">在线编辑与即时重渲染</h3>
                    <p className="panel-subtitle">
                      保存修改后将立即重新渲染 3:4 PNG 卡片，并复跑合规与去重门禁校验。
                    </p>
                  </div>
                  <button
                    className="btn btn-primary"
                    disabled={busyAction !== null}
                    type="submit"
                  >
                    <Save size={14} />
                    {busyAction === 'save' ? '重渲染中...' : '保存并重渲染复检'}
                  </button>
                </div>

                <div className="grid-2">
                  <div className="field">
                    <label htmlFor="v-title">
                      <span>小红书笔记标题</span>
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
                      <label htmlFor="v-tpl">卡片模板</label>
                      <select
                        id="v-tpl"
                        className="select"
                        value={templateId}
                        onChange={(e) => setTemplateId(e.target.value as TemplateId)}
                      >
                        {TEMPLATE_IDS.map((t) => (
                          <option key={t} value={t}>
                            {TEMPLATE_LABELS[t]}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div className="field">
                      <label htmlFor="v-tags">话题标签（逗号分隔）</label>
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
                    <span>正文文案</span>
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
                  <span>开启小红书 AI 生成内容合规声明（默认开启）</span>
                </label>

                <div className="stack" style={{ gap: 12 }}>
                  <div className="row-between">
                    <strong>结构化 3:4 卡片内容（{cards.length} 张）</strong>
                    <button className="btn btn-sm" onClick={addCard} type="button">
                      <Plus size={13} />
                      新增卡片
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
                            卡片 {String(idx + 1).padStart(2, '0')}
                          </span>
                          <select
                            aria-label={`卡片 ${idx + 1} 类型`}
                            className="select"
                            style={{ width: 110, padding: '4px 8px' }}
                            value={card.kind}
                            onChange={(e) =>
                              updateCardField(idx, 'kind', e.target.value as CardKind)
                            }
                          >
                            <option value="cover">{CARD_KIND_LABELS.cover}</option>
                            <option value="body">{CARD_KIND_LABELS.body}</option>
                          </select>
                        </div>
                        <button
                          className="btn btn-sm btn-danger"
                          disabled={cards.length <= 1}
                          onClick={() => removeCard(idx)}
                          type="button"
                        >
                          <Trash2 size={12} />
                          删除
                        </button>
                      </div>

                      <div className="grid-2" style={{ gap: 10 }}>
                        <div className="field">
                          <label>卡片标题</label>
                          <input
                            className="input"
                            value={card.heading}
                            onChange={(e) => updateCardField(idx, 'heading', e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label>本地配图路径（选填）</label>
                          <input
                            className="input mono"
                            placeholder="选填实拍图或无字配图本地路径"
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
                          <label>要点列表（每行一条）</label>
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
                            <label>卡片正文</label>
                            <input
                              className="input"
                              value={card.body}
                              onChange={(e) => updateCardField(idx, 'body', e.target.value)}
                            />
                          </div>
                          <div className="field">
                            <label>卡片页脚</label>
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
