import { useCallback, useEffect, useState } from 'react';
import {
  CheckSquare,
  FilePlus2,
  Lock,
  RefreshCw,
  ScrollText,
  Settings,
  Shield,
} from 'lucide-react';
import type {
  AccountVariant,
  AdapterPackStateResponse,
  AppSettingsView,
  AuditEvent,
  Brief,
  ChannelAccount,
  DraftDelivery,
  HealthResponse,
  Persona,
  ProhibitedRule,
  ProxyEndpoint,
} from '@account-control/shared-types';
import {
  api,
  formatError,
  getRuntimeInfo,
  initDesktopRuntime,
  isRecoveryRequiredError,
} from './api/client.js';
import { ToastBar, type ToastMessage } from './components/ToastBar.js';
import { AccountsView } from './views/AccountsView.js';
import { BriefStudioView } from './views/BriefStudioView.js';
import { DeliveriesAuditView } from './views/DeliveriesAuditView.js';
import { RecoveryView } from './views/RecoveryView.js';
import { ReviewGateView } from './views/ReviewGateView.js';
import { SettingsView } from './views/SettingsView.js';

type NavSection = 'accounts' | 'briefs' | 'review' | 'deliveries' | 'settings';

const SECTION_META: Record<NavSection, { title: string; subtitle: string }> = {
  accounts: {
    title: '账号与隔离',
    subtitle: '人设档案、多执行后端（内置浏览器 / AdsPower / BitBrowser）、环境预检、熔断接管与探针巡检',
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
  settings: {
    title: '系统设置',
    subtitle: 'BYOK AI 模型配置、外部指纹浏览器控制地址与 Ed25519 签名平台规则包热更新',
  },
};

export function App() {
  const [section, setSection] = useState<NavSection>('accounts');
  const [runtimeReady, setRuntimeReady] = useState(false);
  const [isDesktop, setIsDesktop] = useState(false);
  const [apiBaseUrl, setApiBaseUrl] = useState('/api/v1');

  const [health, setHealth] = useState<HealthResponse | null>(null);
  const [recoveryRequired, setRecoveryRequired] = useState(false);
  const [recoveryReason, setRecoveryReason] = useState<string | null>(null);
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
  const [settings, setSettings] = useState<AppSettingsView | null>(null);
  const [adapterPack, setAdapterPack] = useState<AdapterPackStateResponse | null>(null);

  const notify = useCallback((tone: 'emerald' | 'rose' | 'amber', text: string) => {
    setToast({ id: Date.now(), tone, text });
  }, []);

  const refreshAll = useCallback(async () => {
    setLoading(true);
    try {
      const h = await api.getHealth();
      setHealth(h);
      setBackendOfflineError(null);

      if (h.recovery_required) {
        setRecoveryRequired(true);
        return;
      }

      setRecoveryRequired(false);
      setRecoveryReason(null);

      const [
        nextPersonas,
        nextProxies,
        nextAccounts,
        nextBriefs,
        nextReview,
        nextDeliveries,
        nextRules,
        nextAudit,
        nextSettings,
        nextAdapterPack,
      ] = await Promise.all([
        api.listPersonas(),
        api.listProxies(),
        api.listAccounts(),
        api.listBriefs(),
        api.listReviewQueue(),
        api.listDeliveries(),
        api.getComplianceRules(),
        api.listAuditEvents(),
        api.getSettings(),
        api.getAdapterPacks(),
      ]);

      setPersonas(nextPersonas);
      setProxies(nextProxies);
      setAccounts(nextAccounts);
      setBriefs(nextBriefs);
      setReviewQueue(nextReview);
      setDeliveries(nextDeliveries);
      setComplianceRules(nextRules);
      setAuditEvents(nextAudit);
      setSettings(nextSettings);
      setAdapterPack(nextAdapterPack);
    } catch (err) {
      if (isRecoveryRequiredError(err)) {
        setRecoveryRequired(true);
        setRecoveryReason(err instanceof Error ? err.message : formatError(err));
        setBackendOfflineError(null);
      } else {
        setHealth(null);
        setBackendOfflineError(formatError(err));
      }
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    async function bootstrap() {
      try {
        const desktopBootstrap = await initDesktopRuntime();
        if (cancelled) return;
        const info = getRuntimeInfo();
        setIsDesktop(info.isDesktop);
        setApiBaseUrl(info.apiBaseUrl);
        if (desktopBootstrap?.recovery_required) {
          setRecoveryRequired(true);
          setRecoveryReason(desktopBootstrap.recovery_reason ?? null);
        }
      } catch (err) {
        if (!cancelled) {
          setBackendOfflineError(
            `桌面运行环境初始化失败：${formatError(err)}`
          );
        }
      } finally {
        if (!cancelled) {
          setRuntimeReady(true);
        }
      }
    }
    void bootstrap();
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    if (runtimeReady) {
      void refreshAll();
    }
  }, [runtimeReady, refreshAll]);

  const quarantinedCount = accounts.filter((a) => a.status === 'quarantined').length;
  const reconcileCount = deliveries.filter(
    (d) => d.status === 'needs_manual_reconciliation' || d.status === 'ambiguous'
  ).length;
  const aiNeedsSetup = Boolean(settings && !settings.ai_configured);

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
              className={`nav-item ${!recoveryRequired && section === 'accounts' ? 'active' : ''}`}
              disabled={recoveryRequired}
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
              className={`nav-item ${!recoveryRequired && section === 'briefs' ? 'active' : ''}`}
              disabled={recoveryRequired}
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
              className={`nav-item ${!recoveryRequired && section === 'review' ? 'active' : ''}`}
              disabled={recoveryRequired}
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
              className={`nav-item ${!recoveryRequired && section === 'deliveries' ? 'active' : ''}`}
              disabled={recoveryRequired}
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

            <button
              className={`nav-item ${!recoveryRequired && section === 'settings' ? 'active' : ''}`}
              disabled={recoveryRequired}
              onClick={() => setSection('settings')}
              type="button"
            >
              <span className="nav-item-label">
                <Settings size={15} />
                系统设置
              </span>
              {aiNeedsSetup ? (
                <span className="nav-count warn">待配置 AI</span>
              ) : adapterPack ? (
                <span className="nav-count">v{adapterPack.active_version}</span>
              ) : null}
            </button>
          </nav>
        </div>

        <div className="rail-footer">
          <div className="health-row">
            <span className="health-indicator">
              <span className={`dot ${health ? 'dot-ok' : 'dot-err'}`} />
              {health ? 'Rust 核心在线' : 'Rust 核心离线'}
            </span>
            <span className="mono rail-meta-text">
              {health ? `v${health.version}` : apiBaseUrl}
            </span>
          </div>
          <div className="rail-mode-pill">
            {isDesktop && <Lock size={11} />}
            <span>{isDesktop ? '桌面客户端 · 回环加密鉴权' : 'Web 控制台'}</span>
          </div>
          <div className="rail-meta-text">阶段 1.5 · 小红书草稿优先</div>
        </div>
      </aside>

      <div className="main-area">
        <header className="topbar">
          <div>
            <h1>
              {recoveryRequired
                ? '主密钥异常 · 引导式凭证恢复'
                : SECTION_META[section].title}
            </h1>
            <div className="topbar-sub">
              {recoveryRequired
                ? '本地加密主密钥不匹配，已完成只读保护隔离，确认重置旧密文即可恢复正常运行'
                : SECTION_META[section].subtitle}
            </div>
          </div>

          <button
            className="btn"
            disabled={loading || !runtimeReady}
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
                <strong>Rust 核心 API 不可达（{apiBaseUrl}）：</strong> {backendOfflineError}。
                {isDesktop
                  ? '请稍候重试或重启桌面客户端，再点击「同步状态」。'
                  : '请先启动本地 Rust 核心服务，再点击「同步状态」。'}
              </div>
            </div>
          )}

          <ToastBar toast={toast} onDismiss={() => setToast(null)} />

          {!runtimeReady ? (
            <div className="panel empty-state">正在初始化本地运行环境与安全鉴权上下文...</div>
          ) : recoveryRequired ? (
            <RecoveryView
              initialReason={recoveryReason}
              onRecovered={refreshAll}
              onNotify={notify}
            />
          ) : (
            <>
              {aiNeedsSetup && section === 'briefs' && (
                <div className="banner banner-amber" style={{ marginBottom: 16 }}>
                  <div>
                    <strong>尚未配置 AI 模型密钥：</strong>
                    当前无法生成母稿资产或差异化账号变体，请先前往「系统设置」填写您的 OpenAI 兼容接口并完成连通性测试。
                  </div>
                  <button
                    className="btn btn-sm btn-primary"
                    onClick={() => setSection('settings')}
                    type="button"
                  >
                    前往系统设置
                  </button>
                </div>
              )}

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

              {section === 'settings' && (
                <SettingsView
                  settings={settings}
                  adapterPack={adapterPack}
                  onRefresh={refreshAll}
                  onNotify={notify}
                />
              )}
            </>
          )}
        </main>
      </div>
    </div>
  );
}
