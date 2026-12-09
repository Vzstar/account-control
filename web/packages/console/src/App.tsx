import { useCallback, useEffect, useState } from 'react';
import {
  CheckSquare,
  FilePlus2,
  RefreshCw,
  ScrollText,
  Shield,
} from 'lucide-react';
import type {
  AccountVariant,
  AuditEvent,
  Brief,
  ChannelAccount,
  DraftDelivery,
  HealthResponse,
  Persona,
  ProhibitedRule,
  ProxyEndpoint,
} from '@account-control/shared-types';
import { api, formatError } from './api/client.js';
import { ToastBar, type ToastMessage } from './components/ToastBar.js';
import { AccountsView } from './views/AccountsView.js';
import { BriefStudioView } from './views/BriefStudioView.js';
import { DeliveriesAuditView } from './views/DeliveriesAuditView.js';
import { ReviewGateView } from './views/ReviewGateView.js';

type NavSection = 'accounts' | 'briefs' | 'review' | 'deliveries';

const SECTION_META: Record<NavSection, { title: string; subtitle: string }> = {
  accounts: {
    title: '账号与隔离',
    subtitle: '人设档案、独享静态代理、小红书渠道账号、熔断接管与探针巡检',
  },
  briefs: {
    title: '选题工作台',
    subtitle: '提交结构化选题任务、审核母稿资产并监控多账号变体派发',
  },
  review: {
    title: '人工审核台',
    subtitle: '预览 3:4 图文卡片、核验合规与去重门禁、在线编辑重渲染并放行草稿交付',
  },
  deliveries: {
    title: '交付与审计',
    subtitle: '幂等草稿交付队列、人工对账核验、本地违禁词规则与全链路审计日志',
  },
};

export function App() {
  const [section, setSection] = useState<NavSection>('accounts');
  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [backendOfflineError, setBackendOfflineError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [toast, setToast] = useState<ToastMessage | null>(null);

  const [personas, setPersonas] = useState<Persona[]>([]);
  const [proxies, setProxies] = useState<ProxyEndpoint[]>([]);
  const [accounts, setAccounts] = useState<ChannelAccount[]>([]);
  const [briefs, setBriefs] = useState<Brief[]>([]);
  const [reviewQueue, setReviewQueue] = useState<AccountVariant[]>([]);
  const [deliveries, setDeliveries] = useState<DraftDelivery[]>([]);
  const [complianceRules, setComplianceRules] = useState<ProhibitedRule[]>([]);
  const [auditEvents, setAuditEvents] = useState<AuditEvent[]>([]);

  const notify = useCallback((tone: 'emerald' | 'rose' | 'amber', text: string) => {
    setToast({ id: Date.now(), tone, text });
  }, []);

  const refreshAll = useCallback(async () => {
    setLoading(true);
    try {
      const h = await api.getHealth();
      setHealth(h);
      setBackendOfflineError(null);

      const [
        nextPersonas,
        nextProxies,
        nextAccounts,
        nextBriefs,
        nextReview,
        nextDeliveries,
        nextRules,
        nextAudit,
      ] = await Promise.all([
        api.listPersonas(),
        api.listProxies(),
        api.listAccounts(),
        api.listBriefs(),
        api.listReviewQueue(),
        api.listDeliveries(),
        api.getComplianceRules(),
        api.listAuditEvents(),
      ]);

      setPersonas(nextPersonas);
      setProxies(nextProxies);
      setAccounts(nextAccounts);
      setBriefs(nextBriefs);
      setReviewQueue(nextReview);
      setDeliveries(nextDeliveries);
      setComplianceRules(nextRules);
      setAuditEvents(nextAudit);
    } catch (err) {
      setHealth(null);
      setBackendOfflineError(formatError(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void refreshAll();
  }, [refreshAll]);

  const quarantinedCount = accounts.filter((a) => a.status === 'quarantined').length;
  const reconcileCount = deliveries.filter(
    (d) => d.status === 'needs_manual_reconciliation' || d.status === 'ambiguous'
  ).length;

  return (
    <div className="app-shell">
      <aside className="nav-rail">
        <div>
          <div className="brand-block">
            <div className="brand-kicker">本地运营控制台</div>
            <div className="brand-title">
              <span className="brand-dot" />
              账号矩阵控制台
            </div>
          </div>

          <nav className="nav-list" aria-label="主工作区导航">
            <button
              className={`nav-item ${section === 'accounts' ? 'active' : ''}`}
              onClick={() => setSection('accounts')}
              type="button"
            >
              <span className="nav-item-label">
                <Shield size={15} />
                账号与隔离
              </span>
              {quarantinedCount > 0 ? (
                <span className="nav-count alert">{quarantinedCount} 熔断</span>
              ) : (
                <span className="nav-count">{accounts.length}</span>
              )}
            </button>

            <button
              className={`nav-item ${section === 'briefs' ? 'active' : ''}`}
              onClick={() => setSection('briefs')}
              type="button"
            >
              <span className="nav-item-label">
                <FilePlus2 size={15} />
                选题工作台
              </span>
              <span className="nav-count">{briefs.length}</span>
            </button>

            <button
              className={`nav-item ${section === 'review' ? 'active' : ''}`}
              onClick={() => setSection('review')}
              type="button"
            >
              <span className="nav-item-label">
                <CheckSquare size={15} />
                人工审核台
              </span>
              <span className={`nav-count ${reviewQueue.length > 0 ? 'alert' : ''}`}>
                {reviewQueue.length}
              </span>
            </button>

            <button
              className={`nav-item ${section === 'deliveries' ? 'active' : ''}`}
              onClick={() => setSection('deliveries')}
              type="button"
            >
              <span className="nav-item-label">
                <ScrollText size={15} />
                交付与审计
              </span>
              {reconcileCount > 0 ? (
                <span className="nav-count alert">{reconcileCount} 待处理</span>
              ) : (
                <span className="nav-count">{deliveries.length}</span>
              )}
            </button>
          </nav>
        </div>

        <div className="rail-footer">
          <div className="health-row">
            <span className="health-indicator">
              <span className={`dot ${health ? 'dot-ok' : 'dot-err'}`} />
              {health ? 'Rust 核心在线' : 'Rust 核心离线'}
            </span>
            <span className="mono" style={{ fontSize: 11, color: 'var(--ink-rail-muted)' }}>
              {health ? `v${health.version}` : '127.0.0.1:8787'}
            </span>
          </div>
          <div style={{ fontSize: 11, color: 'var(--ink-rail-muted)' }}>
            第一阶段 · 小红书草稿优先
          </div>
        </div>
      </aside>

      <div className="main-area">
        <header className="topbar">
          <div>
            <h1>{SECTION_META[section].title}</h1>
            <div className="topbar-sub">{SECTION_META[section].subtitle}</div>
          </div>

          <button
            className="btn"
            disabled={loading}
            onClick={() => void refreshAll()}
            type="button"
          >
            <RefreshCw size={14} />
            {loading ? '同步中...' : '同步状态'}
          </button>
        </header>

        <main className="workspace-content">
          {backendOfflineError && (
            <div className="banner banner-amber" style={{ marginBottom: 16 }}>
              <div>
                <strong>Rust 核心 API 不可达（127.0.0.1:8787）：</strong> {backendOfflineError}。
                请先启动本地 Rust 核心服务，再点击「同步状态」。
              </div>
            </div>
          )}

          <ToastBar toast={toast} onDismiss={() => setToast(null)} />

          {section === 'accounts' && (
            <AccountsView
              accounts={accounts}
              personas={personas}
              proxies={proxies}
              onRefresh={refreshAll}
              onNotify={notify}
            />
          )}

          {section === 'briefs' && (
            <BriefStudioView
              briefs={briefs}
              accounts={accounts}
              onRefresh={refreshAll}
              onJumpToReview={() => setSection('review')}
              onNotify={notify}
            />
          )}

          {section === 'review' && (
            <ReviewGateView
              queue={reviewQueue}
              onRefresh={refreshAll}
              onNotify={notify}
            />
          )}

          {section === 'deliveries' && (
            <DeliveriesAuditView
              deliveries={deliveries}
              accounts={accounts}
              auditEvents={auditEvents}
              complianceRules={complianceRules}
              onRefresh={refreshAll}
              onNotify={notify}
            />
          )}
        </main>
      </div>
    </div>
  );
}
