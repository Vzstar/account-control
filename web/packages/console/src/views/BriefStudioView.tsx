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

  // Editable Canonical Asset fields when status === canonical_review_pending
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
      onNotify('amber', 'Brief title and topic instruction are required.');
      return;
    }
    if (selectedAccountIds.length === 0) {
      onNotify('amber', 'Select at least one target Channel Account.');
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
      onNotify('emerald', `Brief "${created.title}" submitted.`);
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
      onNotify('emerald', 'Canonical Asset approved; fan-out to target accounts resumed.');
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
          <h2 className="panel-title">Submit Production Brief</h2>
          <p className="panel-subtitle">
            Generates a structured Canonical Asset, then fans out differentiated Account Variants
            and 3:4 Platform Renditions.
          </p>
        </div>

        <div className="field">
          <label htmlFor="brief-title">Brief Title</label>
          <input
            id="brief-title"
            className="input"
            placeholder="e.g. 秋季通勤效率工具清单"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="brief-topic">Topic Instruction</label>
          <textarea
            id="brief-topic"
            className="textarea"
            style={{ minHeight: 100 }}
            placeholder="Describe core angle, target reader pain points, and key facts to highlight..."
            value={topicInstruction}
            onChange={(e) => setTopicInstruction(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="brief-ref">Reference Text / Notes (optional)</label>
          <textarea
            id="brief-ref"
            className="textarea"
            placeholder="Paste source notes, product specs, or quotes..."
            value={referenceText}
            onChange={(e) => setReferenceText(e.target.value)}
          />
        </div>

        <div className="field">
          <label htmlFor="brief-imgs">Raw Local Image Paths (optional, one per line)</label>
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
            <span>Target Channel Accounts ({selectedAccountIds.length} selected)</span>
            <button
              className="btn btn-sm"
              onClick={selectAllActiveAccounts}
              type="button"
            >
              Select Active
            </button>
          </label>
          {accounts.length === 0 ? (
            <div className="empty-state" style={{ padding: 14 }}>
              No Channel Accounts available. Register accounts first.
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
          <span>Pause after Canonical Asset generation for editorial review</span>
        </label>

        <button className="btn btn-accent" disabled={submitting} type="submit">
          <Send size={14} />
          {submitting ? 'Submitting Brief...' : 'Submit Brief'}
        </button>
      </form>

      <div className="stack">
        <div className="panel">
          <div className="panel-header">
            <div>
              <h2 className="panel-title">Production Briefs ({briefs.length})</h2>
              <p className="panel-subtitle">
                Select a Brief to inspect Canonical Asset approval state and Account Variant progress.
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
              Refresh
            </button>
          </div>

          {briefs.length === 0 ? (
            <div className="empty-state">No Briefs submitted yet.</div>
          ) : (
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Brief</th>
                    <th>Status</th>
                    <th>Target Accounts</th>
                    <th>Canonical Review</th>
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
                        <td>{b.require_canonical_review ? 'Required' : 'Auto fan-out'}</td>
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
                  Brief Inspector{briefDetail ? `: ${briefDetail.brief.title}` : ''}
                </h2>
              </div>
              {briefDetail && <BriefStatusBadge status={briefDetail.brief.status} />}
            </div>

            {loadingDetail && <div style={{ color: 'var(--ink-muted)' }}>Loading brief detail...</div>}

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
                      <strong>Canonical Asset</strong>
                      {briefDetail.brief.status === 'canonical_review_pending' && (
                        <span className="badge badge-amber">Awaiting Operator Approval</span>
                      )}
                    </div>

                    {briefDetail.brief.status === 'canonical_review_pending' ? (
                      <div className="stack" style={{ gap: 10 }}>
                        <div className="field">
                          <label htmlFor="ca-headline">Headline</label>
                          <input
                            id="ca-headline"
                            className="input"
                            value={editHeadline}
                            onChange={(e) => setEditHeadline(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ca-angle">Core Angle</label>
                          <input
                            id="ca-angle"
                            className="input"
                            value={editCoreAngle}
                            onChange={(e) => setEditCoreAngle(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ca-points">Key Points (one per line)</label>
                          <textarea
                            id="ca-points"
                            className="textarea"
                            value={editKeyPoints}
                            onChange={(e) => setEditKeyPoints(e.target.value)}
                          />
                        </div>
                        <div className="field">
                          <label htmlFor="ca-outline">Body Outline</label>
                          <textarea
                            id="ca-outline"
                            className="textarea"
                            value={editBodyOutline}
                            onChange={(e) => setEditBodyOutline(e.target.value)}
                          />
                        </div>
                        <div className="grid-2" style={{ gap: 10 }}>
                          <div className="field">
                            <label htmlFor="ca-tags">Suggested Hashtags</label>
                            <input
                              id="ca-tags"
                              className="input"
                              value={editHashtags}
                              onChange={(e) => setEditHashtags(e.target.value)}
                            />
                          </div>
                          <div className="field">
                            <label htmlFor="ca-count">Target Card Count</label>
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
                            {approvingCanonical
                              ? 'Approving...'
                              : 'Approve Canonical Asset & Fan Out'}
                          </button>
                        </div>
                      </div>
                    ) : (
                      <div className="stack" style={{ gap: 6, fontSize: 13 }}>
                        <div>
                          <strong>Headline:</strong> {briefDetail.canonical_asset.headline}
                        </div>
                        <div>
                          <strong>Core Angle:</strong> {briefDetail.canonical_asset.core_angle}
                        </div>
                        <div>
                          <strong>Key Points:</strong>{' '}
                          {briefDetail.canonical_asset.key_points.join(' / ')}
                        </div>
                        <div>
                          <strong>Hashtags:</strong>{' '}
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
                    <strong>Account Variants ({briefDetail.variants.length})</strong>
                    {briefDetail.variants.some((v) => v.status === 'human_review_pending') && (
                      <button
                        className="btn btn-sm btn-accent"
                        onClick={onJumpToReview}
                        type="button"
                      >
                        Open Human Review Gate
                      </button>
                    )}
                  </div>
                  {briefDetail.variants.length === 0 ? (
                    <div style={{ fontSize: 12, color: 'var(--ink-muted)' }}>
                      No Account Variants generated yet.
                    </div>
                  ) : (
                    <div className="table-wrap">
                      <table>
                        <thead>
                          <tr>
                            <th>Account</th>
                            <th>Title</th>
                            <th>Template</th>
                            <th>Status</th>
                            <th>Gates</th>
                          </tr>
                        </thead>
                        <tbody>
                          {briefDetail.variants.map((v) => (
                            <tr key={v.id}>
                              <td>{v.account_display_name ?? v.account_id}</td>
                              <td>{v.title}</td>
                              <td className="mono">{v.template_id}</td>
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
                                      Compliance:{' '}
                                      {v.compliance_report.passed ? 'PASS' : 'FAIL'}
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
                                      Dedup:{' '}
                                      {v.deduplication_report.passed ? 'PASS' : 'FLAG'}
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
