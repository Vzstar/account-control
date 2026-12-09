import { useEffect, useState } from 'react';
import { CheckCircle2, FileText, RefreshCw, Send } from 'lucide-react';
import type {
  Brief,
  BriefDetailResponse,
  CanonicalAsset,
  ChannelAccount,
} from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import {
  AccountStatusBadge,
  BriefStatusBadge,
  VariantStatusBadge,
} from '../components/StatusBadge.js';
import { TEMPLATE_LABELS } from '../i18n/labels.js';

interface BriefStudioViewProps {
  briefs: Brief[];
  accounts: ChannelAccount[];
  onRefresh: () => Promise<void>;
  onJumpToReview: () => void;
  onNotify: (tone: 'emerald' | 'rose' | 'amber', text: string) => void;
}

export function BriefStudioView({
  briefs,
  accounts,
  onRefresh,
  onJumpToReview,
  onNotify,
}: BriefStudioViewProps) {
  const [title, setTitle] = useState('');
  const [topicInstruction, setTopicInstruction] = useState('');
  const [referenceText, setReferenceText] = useState('');
  const [rawImagePathsText, setRawImagePathsText] = useState('');
  const [selectedAccountIds, setSelectedAccountIds] = useState<string[]>([]);
  const [requireCanonicalReview, setRequireCanonicalReview] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  const [selectedBriefId, setSelectedBriefId] = useState<string | null>(null);
  const [briefDetail, setBriefDetail] = useState<BriefDetailResponse | null>(null);
  const [loadingDetail, setLoadingDetail] = useState(false);

  const [editCoreAngle, setEditCoreAngle] = useState('');
  const [editHeadline, setEditHeadline] = useState('');
  const [editKeyPoints, setEditKeyPoints] = useState('');
  const [editBodyOutline, setEditBodyOutline] = useState('');
  const [editHashtags, setEditHashtags] = useState('');
  const [editCardCount, setEditCardCount] = useState('4');
  const [approvingCanonical, setApprovingCanonical] = useState(false);

  useEffect(() => {
    if (!selectedBriefId && briefs.length > 0) {
      setSelectedBriefId(briefs[0]!.id);
    }
  }, [briefs, selectedBriefId]);

  async function loadBriefDetail(id: string) {
    setLoadingDetail(true);
    try {
      const detail = await api.getBriefDetail(id);
      setBriefDetail(detail);
      const ca = detail.canonical_asset;
      if (ca) {
        setEditCoreAngle(ca.core_angle ?? '');
        setEditHeadline(ca.headline ?? '');
        setEditKeyPoints((ca.key_points ?? []).join('\n'));
        setEditBodyOutline(ca.body_outline ?? '');
        setEditHashtags((ca.suggested_hashtags ?? []).join(', '));
        setEditCardCount(String(ca.target_card_count ?? 4));
      }
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setLoadingDetail(false);
    }
  }

  useEffect(() => {
    if (selectedBriefId) {
      void loadBriefDetail(selectedBriefId);
    }
  }, [selectedBriefId]);

  function toggleAccount(id: string) {
    setSelectedAccountIds((prev) =>
      prev.includes(id) ? prev.filter((item) => item !== id) : [...prev, id]
    );
  }

  function selectAllActiveAccounts() {
    const activeIds = accounts
      .filter((a) => a.status === 'active')
      .map((a) => a.id);
    setSelectedAccountIds(activeIds);
  }

  async function handleSubmitBrief(e: React.FormEvent) {
    e.preventDefault();
    if (!title.trim() || !topicInstruction.trim()) {
      onNotify('amber', '请填写选题标题与创作指令。');
      return;
    }
    if (selectedAccountIds.length === 0) {
      onNotify('amber', '请至少选择一个目标渠道账号。');
      return;
    }

    const rawImagePaths = rawImagePathsText
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);

    setSubmitting(true);
    try {
      const created = await api.createBrief({
        title: title.trim(),
        topic_instruction: topicInstruction.trim(),
        ...(referenceText.trim() ? { reference_text: referenceText.trim() } : {}),
        ...(rawImagePaths.length > 0 ? { raw_image_paths: rawImagePaths } : {}),
        target_account_ids: selectedAccountIds,
        require_canonical_review: requireCanonicalReview,
      });
      setTitle('');
      setTopicInstruction('');
      setReferenceText('');
      setRawImagePathsText('');
      await onRefresh();
      setSelectedBriefId(created.id);
      await loadBriefDetail(created.id);
      onNotify('emerald', `选题「${created.title}」已提交。`);
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setSubmitting(false);
    }
  }

  async function handleApproveCanonical() {
    if (!briefDetail) return;
    setApprovingCanonical(true);
    try {
      const canonicalAsset: CanonicalAsset = {
        core_angle: editCoreAngle.trim(),
        headline: editHeadline.trim(),
        key_points: editKeyPoints
          .split(/\r?\n/)
          .map((line) => line.trim())
          .filter(Boolean),
        body_outline: editBodyOutline.trim(),
        suggested_hashtags: editHashtags
          .split(/[,，\s]+/)
          .map((t) => t.replace(/^#/, '').trim())
          .filter(Boolean),
        target_card_count: Math.max(2, Number.parseInt(editCardCount, 10) || 4),
      };

      await api.approveCanonical(briefDetail.brief.id, {
        canonical_asset: canonicalAsset,
      });
      await onRefresh();
      await loadBriefDetail(briefDetail.brief.id);
      onNotify('emerald', '母稿已审核通过，正在向目标账号派发变体。');
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setApprovingCanonical(false);
    }
  }

  return (
    <div className="grid-sidebar" style={{ gridTemplateColumns: '420px minmax(0, 1fr)' }}>
      <form className="panel stack" onSubmit={handleSubmitBrief}>
        <div>
          <h2 className="panel-title">提交选题任务</h2>
          <p className="panel-subtitle">
            先生成结构化母稿资产，再按各账号人设派发差异化文案变体与 3:4 图文卡片。
          </p>
        </div>

        <div className="field">
          <label htmlFor="brief-title">选题标题</label>
          <input
            id="brief-title"
            className="input"
            placeholder="例如：秋季通勤效率工具清单"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="brief-topic">创作指令</label>
          <textarea
            id="brief-topic"
            className="textarea"
            style={{ minHeight: 100 }}
            placeholder="说明核心观点、目标读者痛点及必须涵盖的关键信息..."
            value={topicInstruction}
            onChange={(e) => setTopicInstruction(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="brief-ref">参考素材 / 补充笔记（选填）</label>
          <textarea
            id="brief-ref"
            className="textarea"
            placeholder="粘贴原始笔记、产品参数或参考资料..."
            value={referenceText}
            onChange={(e) => setReferenceText(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="brief-imgs">本地原始图片路径（选填，每行一条）</label>
          <textarea
            id="brief-imgs"
            className="textarea mono"
            style={{ minHeight: 60 }}
            placeholder="D:/assets/photo-01.png"
            value={rawImagePathsText}
            onChange={(e) => setRawImagePathsText(e.target.value)}
          />
        </div>

        <div className="field">
          <label>
            <span>目标渠道账号（已选 {selectedAccountIds.length} 个）</span>
            <button
              className="btn btn-sm"
              onClick={selectAllActiveAccounts}
              type="button"
            >
              全选运行中账号
            </button>
          </label>
          {accounts.length === 0 ? (
            <div className="empty-state" style={{ padding: 14 }}>
              暂无可用渠道账号，请先前往「账号与隔离」登记账号。
            </div>
          ) : (
            <div
              className="stack"
              style={{
                gap: 6,
                maxHeight: 190,
                overflowY: 'auto',
                border: '1px solid var(--border-subtle)',
                borderRadius: 6,
                padding: 8,
              }}
            >
              {accounts.map((acc) => {
                const checked = selectedAccountIds.includes(acc.id);
                return (
                  <label
                    key={acc.id}
                    className="row-between"
                    style={{
                      padding: '4px 6px',
                      borderRadius: 4,
                      background: checked ? 'var(--accent-soft)' : 'transparent',
                      cursor: 'pointer',
                    }}
                  >
                    <span className="checkbox-row">
                      <input
                        type="checkbox"
                        checked={checked}
                        onChange={() => toggleAccount(acc.id)}
                      />
                      <span style={{ fontWeight: 600 }}>{acc.display_name}</span>
                    </span>
                    <AccountStatusBadge status={acc.status} />
                  </label>
                );
              })}
            </div>
          )}
        </div>

        <label className="checkbox-row">
          <input
            type="checkbox"
            checked={requireCanonicalReview}
            onChange={(e) => setRequireCanonicalReview(e.target.checked)}
          />
          <span>生成母稿后暂停，等待人工审核确认再派发变体</span>
        </label>

        <button className="btn btn-accent" disabled={submitting} type="submit">
          <Send size={14} />
          {submitting ? '提交中...' : '提交选题'}
        </button>
      </form>

      <div className="stack">
        <div className="panel">
          <div className="panel-header">
            <div>
              <h2 className="panel-title">选题任务列表（{briefs.length}）</h2>
              <p className="panel-subtitle">
                点击任一选题，查看母稿审核状态与各账号变体生成进度。
              </p>
            </div>
            <button
              className="btn btn-sm"
              onClick={() => {
                void onRefresh();
                if (selectedBriefId) void loadBriefDetail(selectedBriefId);
              }}
              type="button"
            >
              <RefreshCw size={13} />
              刷新
            </button>
          </div>

          {briefs.length === 0 ? (
            <div className="empty-state">尚未提交任何选题任务。</div>
          ) : (
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>选题</th>
                    <th>状态</th>
                    <th>目标账号数</th>
                    <th>母稿审核</th>
                  </tr>
                </thead>
                <tbody>
                  {briefs.map((b) => {
                    const isSelected = b.id === selectedBriefId;
                    return (
                      <tr
                        key={b.id}
                        onClick={() => setSelectedBriefId(b.id)}
                        style={{
                          cursor: 'pointer',
                          background: isSelected ? '#fffafb' : undefined,
                        }}
                      >
                        <td>
                          <div style={{ fontWeight: 700 }}>{b.title}</div>
                          <div className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                            {b.id}
                          </div>
                        </td>
                        <td>
                          <BriefStatusBadge status={b.status} />
                        </td>
                        <td className="mono">{b.target_account_ids?.length ?? 0}</td>
                        <td>{b.require_canonical_review ? '需人工确认' : '自动派发'}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          )}
        </div>

        {selectedBriefId && (
          <div className="panel stack">
            <div className="row-between">
              <div className="row">
                <FileText size={16} />
                <h2 className="panel-title">
                  选题详情{briefDetail ? `：${briefDetail.brief.title}` : ''}
                </h2>
              </div>
              {briefDetail && <BriefStatusBadge status={briefDetail.brief.status} />}
            </div>

            {loadingDetail && (
              <div style={{ color: 'var(--ink-muted)' }}>正在加载选题详情...</div>
            )}

            {!loadingDetail && briefDetail && (
              <>
                <div style={{ fontSize: 13, color: 'var(--ink-secondary)' }}>
                  {briefDetail.brief.topic_instruction}
                </div>

                {briefDetail.brief.error_message && (
                  <div className="banner banner-rose">{briefDetail.brief.error_message}</div>
                )}

                {briefDetail.canonical_asset && (
                  <div
                    className="stack"
                    style={{
                      padding: 14,
                      borderRadius: 8,
                      background: 'var(--bg-subtle)',
                      border: '1px solid var(--border-subtle)',
                    }}
                  >
                    <div className="row-between">
                      <strong>母稿资产</strong>
                      {briefDetail.brief.status === 'canonical_review_pending' && (
                        <span className="badge badge-amber">待人工审核确认</span>
                      )}
                    </div>

                    {briefDetail.brief.status === 'canonical_review_pending' ? (
                      <div className="stack" style={{ gap: 10 }}>
                        <div className="field">
                          <label htmlFor="ca-headline">核心标题</label>
                          <input
                            id="ca-headline"
                            className="input"
                            value={editHeadline}
                            onChange={(e) => setEditHeadline(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ca-angle">核心切入点</label>
                          <input
                            id="ca-angle"
                            className="input"
                            value={editCoreAngle}
                            onChange={(e) => setEditCoreAngle(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ca-points">核心要点（每行一条）</label>
                          <textarea
                            id="ca-points"
                            className="textarea"
                            value={editKeyPoints}
                            onChange={(e) => setEditKeyPoints(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ca-outline">正文大纲</label>
                          <textarea
                            id="ca-outline"
                            className="textarea"
                            value={editBodyOutline}
                            onChange={(e) => setEditBodyOutline(e.target.value)}
                          />
                        </div>
                        <div className="grid-2" style={{ gap: 10 }}>
                          <div className="field">
                            <label htmlFor="ca-tags">建议话题标签</label>
                            <input
                              id="ca-tags"
                              className="input"
                              value={editHashtags}
                              onChange={(e) => setEditHashtags(e.target.value)}
                            />
                          </div>
                          <div className="field">
                            <label htmlFor="ca-count">目标卡片张数</label>
                            <input
                              id="ca-count"
                              type="number"
                              min={2}
                              max={9}
                              className="input mono"
                              value={editCardCount}
                              onChange={(e) => setEditCardCount(e.target.value)}
                            />
                          </div>
                        </div>
                        <div>
                          <button
                            className="btn btn-emerald"
                            disabled={approvingCanonical}
                            onClick={() => void handleApproveCanonical()}
                            type="button"
                          >
                            <CheckCircle2 size={15} />
                            {approvingCanonical ? '放行中...' : '通过母稿并派发变体'}
                          </button>
                        </div>
                      </div>
                    ) : (
                      <div className="stack" style={{ gap: 6, fontSize: 13 }}>
                        <div>
                          <strong>核心标题：</strong>
                          {briefDetail.canonical_asset.headline}
                        </div>
                        <div>
                          <strong>核心切入点：</strong>
                          {briefDetail.canonical_asset.core_angle}
                        </div>
                        <div>
                          <strong>核心要点：</strong>
                          {briefDetail.canonical_asset.key_points.join(' / ')}
                        </div>
                        <div>
                          <strong>话题标签：</strong>
                          {briefDetail.canonical_asset.suggested_hashtags
                            .map((t) => `#${t.replace(/^#/, '')}`)
                            .join(' ')}
                        </div>
                      </div>
                    )}
                  </div>
                )}

                <div>
                  <div className="row-between" style={{ marginBottom: 8 }}>
                    <strong>账号变体（{briefDetail.variants.length}）</strong>
                    {briefDetail.variants.some((v) => v.status === 'human_review_pending') && (
                      <button
                        className="btn btn-sm btn-accent"
                        onClick={onJumpToReview}
                        type="button"
                      >
                        前往人工审核台
                      </button>
                    )}
                  </div>
                  {briefDetail.variants.length === 0 ? (
                    <div style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
                      暂未生成账号变体。
                    </div>
                  ) : (
                    <div className="table-wrap">
                      <table>
                        <thead>
                          <tr>
                            <th>账号</th>
                            <th>笔记标题</th>
                            <th>模板</th>
                            <th>状态</th>
                            <th>门禁结果</th>
                          </tr>
                        </thead>
                        <tbody>
                          {briefDetail.variants.map((v) => (
                            <tr key={v.id}>
                              <td>{v.account_display_name ?? v.account_id}</td>
                              <td>{v.title}</td>
                              <td>{TEMPLATE_LABELS[v.template_id]}</td>
                              <td>
                                <VariantStatusBadge status={v.status} />
                              </td>
                              <td>
                                <div className="row" style={{ gap: 6 }}>
                                  {v.compliance_report && (
                                    <span
                                      className={`badge ${
                                        v.compliance_report.passed
                                          ? 'badge-emerald'
                                          : 'badge-rose'
                                      }`}
                                    >
                                      合规：{v.compliance_report.passed ? '通过' : '未通过'}
                                    </span>
                                  )}
                                  {v.deduplication_report && (
                                    <span
                                      className={`badge ${
                                        v.deduplication_report.passed
                                          ? 'badge-emerald'
                                          : 'badge-rose'
                                      }`}
                                    >
                                      去重：{v.deduplication_report.passed ? '通过' : '告警'}
                                    </span>
                                  )}
                                </div>
                              </td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>
                  )}
                </div>
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
