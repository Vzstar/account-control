import { useCallback, useEffect, useState } from 'react';
import {
  Database,
  KeyRound,
  RefreshCw,
  ShieldAlert,
  ShieldCheck,
} from 'lucide-react';
import type { VaultRecoveryStatus } from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import { Badge } from '../components/StatusBadge.js';

interface RecoveryViewProps {
  initialReason?: string | null;
  onRecovered: () => Promise<void>;
  onNotify: (tone: 'emerald' | 'rose' | 'amber', text: string) => void;
}

const PRESERVED_COUNT_ITEMS: ReadonlyArray<{
  key: keyof VaultRecoveryStatus['preserved_counts'];
  label: string;
}> = [
  { key: 'personas', label: '人设档案' },
  { key: 'accounts', label: '渠道账号' },
  { key: 'briefs', label: '选题任务' },
  { key: 'variants', label: '账号变体' },
  { key: 'renditions', label: '平台成品' },
  { key: 'deliveries', label: '草稿交付' },
  { key: 'audit_events', label: '审计事件' },
];

export function RecoveryView({
  initialReason,
  onRecovered,
  onNotify,
}: RecoveryViewProps) {
  const [status, setStatus] = useState<VaultRecoveryStatus | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [resetting, setResetting] = useState(false);

  const loadStatus = useCallback(async () => {
    setLoading(true);
    setLoadError(null);
    try {
      const next = await api.getRecoveryStatus();
      setStatus(next);
      if (!next.recovery_required) {
        await onRecovered();
      }
    } catch (err) {
      setLoadError(formatError(err));
    } finally {
      setLoading(false);
    }
  }, [onRecovered]);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  async function handleReset() {
    if (!confirmed) {
      onNotify('amber', '请先勾选确认框，再执行加密凭证重置。');
      return;
    }
    setResetting(true);
    try {
      const res = await api.resetCredentials({ confirm: true });
      onNotify(
        'emerald',
        res.message || '主密钥与加密凭证已重置，业务数据已完整保留，正在恢复控制台。'
      );
      await onRecovered();
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setResetting(false);
    }
  }

  const effectiveReason =
    status?.reason ||
    initialReason ||
    '本地 SQLite 数据库中的密钥校验哨兵与当前系统主密钥不匹配。';

  return (
    <div className="recovery-shell">
      <div className="panel recovery-card stack">
        <div className="row-between">
          <div className="row">
            <div className="recovery-icon-wrap">
              <ShieldAlert size={22} />
            </div>
            <div>
              <h2 className="panel-title">主密钥不匹配 · 引导式加密凭证恢复</h2>
              <p className="panel-subtitle">
                应用已安全进入只读锁定保护模式，不会损坏本地数据库或进入崩溃重启循环。
              </p>
            </div>
          </div>
          <button
            className="btn btn-sm"
            disabled={loading || resetting}
            onClick={() => void loadStatus()}
            type="button"
          >
            <RefreshCw size={13} />
            {loading ? '检测中...' : '重新检测状态'}
          </button>
        </div>

        <div className="banner banner-rose">
          <div className="stack" style={{ gap: 6 }}>
            <strong>触发原因诊断</strong>
            <div>{effectiveReason}</div>
            <div className="recovery-hint">
              常见原因：重装 Windows 系统、将数据目录迁移至新电脑、或 Windows 凭据管理器中的本应用主密钥条目已被手动删除或重置。
            </div>
          </div>
        </div>

        {loadError && (
          <div className="banner banner-amber">
            <div>获取恢复状态详情失败：{loadError}</div>
          </div>
        )}

        <div className="grid-2">
          <div className="recovery-box recovery-box-danger stack">
            <div className="row-between">
              <strong>重置时将清除的无法解密凭据</strong>
              <Badge tone="rose">仅清理密文</Badge>
            </div>
            <ul className="recovery-list">
              <li>已加密保存的 BYOK AI 模型 API Key（简易模式与高级模式）</li>
              <li>静态代理节点的加密认证密码</li>
              <li>内置浏览器（builtin_browser）的加密登录态密文</li>
            </ul>
            <div className="recovery-hint">
              随后系统将自动生成全新的 32 字节 AEAD 主密钥并写入 Windows 凭据管理器，恢复后重新填写 AI 密钥并扫码登录账号即可继续运营。
            </div>
          </div>

          <div className="recovery-box recovery-box-safe stack">
            <div className="row-between">
              <span className="row" style={{ gap: 6 }}>
                <ShieldCheck size={15} color="var(--emerald)" />
                <strong>100% 完整保留的业务数据</strong>
              </span>
              <Badge tone="emerald">零数据丢失</Badge>
            </div>
            <div className="recovery-hint">
              以下全部非敏感业务资产、账号配置与历史审计记录均保留在本地 SQLite 中，不会被删除：
            </div>
            <div className="recovery-counts-grid">
              {PRESERVED_COUNT_ITEMS.map((item) => (
                <div key={item.key} className="metric-card">
                  <div className="metric-label">{item.label}</div>
                  <div className="metric-value mono">
                    {status ? status.preserved_counts[item.key] : '—'}
                  </div>
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="recovery-confirm-bar stack">
          <div className="row" style={{ gap: 8 }}>
            <Database size={15} color="var(--ink-secondary)" />
            <strong>确认执行非破坏性凭证重置</strong>
          </div>

          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={confirmed}
              disabled={resetting}
              onChange={(e) => setConfirmed(e.target.checked)}
            />
            <span>
              我已确认：仅重置无法解密的敏感凭据并重新生成系统主密钥，完整保留上述全部人设、账号、选题、变体、成品、草稿交付与审计日志记录。
            </span>
          </label>

          <div className="row-between">
            <span className="recovery-hint">
              重置完成后将立即解锁控制台主界面；外部指纹浏览器（AdsPower / BitBrowser）的环境绑定与外部 Cookie 不受影响。
            </span>
            <button
              className="btn btn-accent"
              disabled={!confirmed || resetting || loading}
              onClick={() => void handleReset()}
              type="button"
            >
              <KeyRound size={15} />
              {resetting ? '正在重置主密钥...' : '重置加密凭证并恢复运行'}
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}
