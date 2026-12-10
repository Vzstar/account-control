import { useEffect, useState } from 'react';
import {
  AlertTriangle,
  CheckCircle2,
  Cpu,
  Download,
  Globe,
  KeyRound,
  Plug,
  RotateCcw,
  Save,
  ShieldCheck,
  Upload,
  XCircle,
} from 'lucide-react';
import type {
  AdapterPackStateResponse,
  AiRoleSettingsInput,
  AiRoleSettingsView,
  AppSettingsView,
  SettingsMode,
  SignedAdapterPackEnvelope,
  TestAiConnectionResponse,
  UpdateAppSettingsRequest,
} from '@account-control/shared-types';
import { api, formatError } from '../api/client.js';
import { AdapterPackStatusBadge, Badge } from '../components/StatusBadge.js';
import {
  SETTINGS_MODE_LABELS,
  formatAiTestErrorCode,
} from '../i18n/labels.js';

interface SettingsViewProps {
  settings: AppSettingsView | null;
  adapterPack: AdapterPackStateResponse | null;
  onRefresh: () => Promise<void>;
  onNotify: (tone: 'emerald' | 'rose' | 'amber', text: string) => void;
}

interface RoleFormState {
  base_url: string;
  model: string;
  api_key: string;
  clear_api_key: boolean;
}

function toRoleFormState(role?: AiRoleSettingsView | null): RoleFormState {
  return {
    base_url: role?.base_url ?? '',
    model: role?.model ?? '',
    api_key: '',
    clear_api_key: false,
  };
}

function toRoleInput(state: RoleFormState): AiRoleSettingsInput {
  return {
    base_url: state.base_url.trim(),
    model: state.model.trim(),
    ...(state.api_key.trim() ? { api_key: state.api_key.trim() } : {}),
    ...(state.clear_api_key ? { clear_api_key: true } : {}),
  };
}

function isSignedAdapterPackEnvelope(value: unknown): value is SignedAdapterPackEnvelope {
  if (typeof value !== 'object' || value === null) return false;
  const record = value as Record<string, unknown>;
  return (
    typeof record.key_id === 'string' &&
    typeof record.signature_base64 === 'string' &&
    typeof record.payload === 'object' &&
    record.payload !== null
  );
}

export function SettingsView({
  settings,
  adapterPack,
  onRefresh,
  onNotify,
}: SettingsViewProps) {
  const [settingsMode, setSettingsMode] = useState<SettingsMode>('simple');
  const [simpleBaseUrl, setSimpleBaseUrl] = useState('');
  const [simpleModel, setSimpleModel] = useState('');
  const [simpleEmbeddingModel, setSimpleEmbeddingModel] = useState('');
  const [simpleApiKey, setSimpleApiKey] = useState('');
  const [clearSimpleKey, setClearSimpleKey] = useState(false);

  const [canonicalWriter, setCanonicalWriter] = useState<RoleFormState>(toRoleFormState());
  const [variantAdapter, setVariantAdapter] = useState<RoleFormState>(toRoleFormState());
  const [embeddingRole, setEmbeddingRole] = useState<RoleFormState>(toRoleFormState());
  const [imageGenRole, setImageGenRole] = useState<RoleFormState>(toRoleFormState());

  const [adspowerUrl, setAdspowerUrl] = useState('http://127.0.0.1:50325');
  const [bitbrowserUrl, setBitbrowserUrl] = useState('http://127.0.0.1:54345');
  const [browserExecutablePath, setBrowserExecutablePath] = useState('');
  const [preflightProbeUrl, setPreflightProbeUrl] = useState('');
  const [manifestUrl, setManifestUrl] = useState('');

  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [aiTestResult, setAiTestResult] = useState<TestAiConnectionResponse | null>(null);
  const [importJsonText, setImportJsonText] = useState('');
  const [importFileName, setImportFileName] = useState<string | null>(null);

  useEffect(() => {
    if (!settings) return;
    setSettingsMode(settings.settings_mode);
    setSimpleBaseUrl(settings.simple_base_url ?? '');
    setSimpleModel(settings.simple_model ?? '');
    setSimpleEmbeddingModel(settings.simple_embedding_model ?? '');
    setSimpleApiKey('');
    setClearSimpleKey(false);

    setCanonicalWriter(toRoleFormState(settings.canonical_writer));
    setVariantAdapter(toRoleFormState(settings.variant_adapter));
    setEmbeddingRole(toRoleFormState(settings.embedding));
    setImageGenRole(toRoleFormState(settings.optional_image_gen));

    setAdspowerUrl(settings.adspower_api_url || 'http://127.0.0.1:50325');
    setBitbrowserUrl(settings.bitbrowser_api_url || 'http://127.0.0.1:54345');
    setBrowserExecutablePath(settings.browser_executable_path ?? '');
    setPreflightProbeUrl(settings.preflight_egress_probe_url ?? '');
    setManifestUrl(settings.adapter_pack_manifest_url ?? '');
  }, [settings]);

  function buildUpdatePayload(): UpdateAppSettingsRequest {
    return {
      settings_mode: settingsMode,
      simple_base_url: simpleBaseUrl.trim(),
      simple_model: simpleModel.trim(),
      simple_embedding_model: simpleEmbeddingModel.trim(),
      ...(simpleApiKey.trim() ? { simple_api_key: simpleApiKey.trim() } : {}),
      clear_simple_api_key: clearSimpleKey,
      canonical_writer: toRoleInput(canonicalWriter),
      variant_adapter: toRoleInput(variantAdapter),
      embedding: toRoleInput(embeddingRole),
      optional_image_gen: toRoleInput(imageGenRole),
      adspower_api_url: adspowerUrl.trim() || 'http://127.0.0.1:50325',
      bitbrowser_api_url: bitbrowserUrl.trim() || 'http://127.0.0.1:54345',
      browser_executable_path: browserExecutablePath.trim(),
      adapter_pack_manifest_url: manifestUrl.trim(),
      preflight_egress_probe_url: preflightProbeUrl.trim(),
    };
  }

  async function handleSaveSettings(successMsg: string) {
    setBusyKey('save-settings');
    try {
      await api.updateSettings(buildUpdatePayload());
      setSimpleApiKey('');
      setClearSimpleKey(false);
      setCanonicalWriter((prev) => ({ ...prev, api_key: '', clear_api_key: false }));
      setVariantAdapter((prev) => ({ ...prev, api_key: '', clear_api_key: false }));
      setEmbeddingRole((prev) => ({ ...prev, api_key: '', clear_api_key: false }));
      setImageGenRole((prev) => ({ ...prev, api_key: '', clear_api_key: false }));
      await onRefresh();
      onNotify('emerald', successMsg);
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleTestAiConnection() {
    setBusyKey('test-ai');
    setAiTestResult(null);
    try {
      const candidateBaseUrl =
        settingsMode === 'simple'
          ? simpleBaseUrl.trim()
          : canonicalWriter.base_url.trim();
      const candidateModel =
        settingsMode === 'simple'
          ? simpleModel.trim()
          : canonicalWriter.model.trim();
      const candidateKey =
        settingsMode === 'simple'
          ? simpleApiKey.trim()
          : canonicalWriter.api_key.trim();

      const res = await api.testAiConnection({
        ...(candidateBaseUrl ? { base_url: candidateBaseUrl } : {}),
        ...(candidateModel ? { model: candidateModel } : {}),
        ...(candidateKey ? { api_key: candidateKey } : {}),
      });
      setAiTestResult(res);
      if (res.ok) {
        onNotify(
          'emerald',
          `AI 接口连通性测试通过（模型 ${res.model}，耗时 ${res.latency_ms} ms）。`
        );
      } else {
        onNotify(
          'rose',
          `AI 接口连通性测试失败：${formatAiTestErrorCode(res.error_code)}`
        );
      }
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleCheckRemoteUpdate() {
    setBusyKey('check-update');
    try {
      const next = await api.checkAdapterPackUpdate(manifestUrl.trim() || undefined);
      await onRefresh();
      onNotify(
        'emerald',
        `远端规则包校验完成，当前生效版本：v${next.active_version}。`
      );
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleImportFileChange(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    if (!file) return;
    try {
      const text = await file.text();
      setImportJsonText(text);
      setImportFileName(file.name);
      onNotify('emerald', `已读取本地规则包文件「${file.name}」，请点击「验签并导入规则包」激活。`);
    } catch (err) {
      onNotify('rose', `读取文件失败：${formatError(err)}`);
    } finally {
      e.target.value = '';
    }
  }

  async function handleImportLocalPack() {
    const trimmed = importJsonText.trim();
    if (!trimmed) {
      onNotify('amber', '请先选择本地签名规则包 .json 文件或粘贴完整 JSON 内容。');
      return;
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(trimmed);
    } catch (err) {
      onNotify(
        'rose',
        `JSON 格式解析失败：${err instanceof Error ? err.message : String(err)}`
      );
      return;
    }

    if (!isSignedAdapterPackEnvelope(parsed)) {
      onNotify(
        'rose',
        '签名规则包结构无效：必须包含 key_id、signature_base64 与 payload 字段。'
      );
      return;
    }

    setBusyKey('import-pack');
    try {
      const next = await api.importAdapterPack(parsed);
      setImportJsonText('');
      setImportFileName(null);
      await onRefresh();
      onNotify(
        'emerald',
        `Ed25519 验签通过，已激活平台规则包 v${next.active_version}。`
      );
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyKey(null);
    }
  }

  async function handleRollbackPack() {
    setBusyKey('rollback-pack');
    try {
      const next = await api.rollbackAdapterPack();
      await onRefresh();
      onNotify(
        'amber',
        `已回滚平台规则包至稳定版本 v${next.active_version}。`
      );
    } catch (err) {
      onNotify('rose', formatError(err));
    } finally {
      setBusyKey(null);
    }
  }

  const advancedRoles: ReadonlyArray<{
    id: string;
    title: string;
    subtitle: string;
    optional?: boolean;
    view?: AiRoleSettingsView | null;
    state: RoleFormState;
    setState: React.Dispatch<React.SetStateAction<RoleFormState>>;
  }> = [
    {
      id: 'canonical_writer',
      title: '母稿策划 (canonical_writer)',
      subtitle: '负责根据选题指令生成结构化母稿资产与核心大纲。',
      view: settings?.canonical_writer,
      state: canonicalWriter,
      setState: setCanonicalWriter,
    },
    {
      id: 'variant_adapter',
      title: '变体改写 (variant_adapter)',
      subtitle: '按不同账号人设风格改写差异化标题、正文与 3:4 卡片结构。',
      view: settings?.variant_adapter,
      state: variantAdapter,
      setState: setVariantAdapter,
    },
    {
      id: 'embedding',
      title: '去重向量 (embedding)',
      subtitle: '生成文本向量以执行同批与 30 天历史相似度去重门禁。',
      view: settings?.embedding,
      state: embeddingRole,
      setState: setEmbeddingRole,
    },
    {
      id: 'optional_image_gen',
      title: '可选配图 (optional_image_gen)',
      subtitle: '选填配图模型接口；留空时仅使用离线 3:4 卡片排版渲染。',
      optional: true,
      view: settings?.optional_image_gen,
      state: imageGenRole,
      setState: setImageGenRole,
    },
  ];

  const canRollback =
    Boolean(adapterPack?.previous_known_good_version) ||
    (adapterPack !== null && adapterPack.status !== 'bundled_baseline');

  return (
    <div className="stack settings-page">
      {/* Section 1: AI BYOK Configuration */}
      <section className="panel stack">
        <div className="panel-header" style={{ marginBottom: 0 }}>
          <div>
            <div className="row" style={{ gap: 8 }}>
              <Cpu size={17} />
              <h2 className="panel-title">AI 模型配置（自带密钥 BYOK）</h2>
              <Badge tone={settings?.ai_configured ? 'emerald' : 'amber'}>
                {settings?.ai_configured ? 'AI 已就绪' : '待配置 AI 密钥'}
              </Badge>
            </div>
            <p className="panel-subtitle">
              所有 API Key 均经由 Rust 核心 AEAD 加密落盘，界面永不明文回显。支持 OpenAI 兼容协议接口。
            </p>
          </div>

          <div className="tab-bar" style={{ marginBottom: 0 }}>
            <button
              className={`tab-btn ${settingsMode === 'simple' ? 'active' : ''}`}
              onClick={() => setSettingsMode('simple')}
              type="button"
            >
              {SETTINGS_MODE_LABELS.simple}
            </button>
            <button
              className={`tab-btn ${settingsMode === 'advanced' ? 'active' : ''}`}
              onClick={() => setSettingsMode('advanced')}
              type="button"
            >
              {SETTINGS_MODE_LABELS.advanced}
            </button>
          </div>
        </div>

        {settings?.env_override_active && (
          <div className="banner banner-amber">
            <div className="row">
              <AlertTriangle size={16} />
              <div>
                <strong>检测到开发者环境变量覆盖生效：</strong>
                当前运行进程已通过环境变量覆盖以下字段（优先级高于页面保存值）：
                <span className="mono" style={{ marginLeft: 6 }}>
                  {settings.env_override_fields.join('、') || 'AI_*'}
                </span>
              </div>
            </div>
          </div>
        )}

        {settingsMode === 'simple' ? (
          <div className="stack">
            <div className="grid-2">
              <div className="field">
                <label htmlFor="ai-simple-base">OpenAI 兼容接口地址（Base URL）</label>
                <input
                  id="ai-simple-base"
                  className="input mono"
                  placeholder="https://api.openai.com/v1"
                  value={simpleBaseUrl}
                  onChange={(e) => setSimpleBaseUrl(e.target.value)}
                />
              </div>

              <div className="field">
                <label htmlFor="ai-simple-key">
                  <span>API Key（换地址后不会沿用原密钥）</span>
                  {settings?.simple_has_api_key ? (
                    <Badge tone="emerald">
                      <KeyRound size={11} />
                      已配置: {settings.simple_api_key_masked || '已加密'}
                    </Badge>
                  ) : (
                    <Badge tone="amber">未配置密钥</Badge>
                  )}
                </label>
                <input
                  id="ai-simple-key"
                  type="password"
                  autoComplete="off"
                  className="input mono"
                  placeholder={
                    settings?.simple_has_api_key
                      ? '使用原地址时，留空可沿用已保存的密钥'
                      : '请输入 sk-...'
                  }
                  value={simpleApiKey}
                  onChange={(e) => {
                    setSimpleApiKey(e.target.value);
                    if (e.target.value) setClearSimpleKey(false);
                  }}
                />
              </div>
            </div>

            <div className="grid-2">
              <div className="field">
                <label htmlFor="ai-simple-model">默认对话 / 策划模型（Default Model）</label>
                <input
                  id="ai-simple-model"
                  className="input mono"
                  placeholder="例如：gpt-4o-mini / deepseek-chat / qwen-plus"
                  value={simpleModel}
                  onChange={(e) => setSimpleModel(e.target.value)}
                />
              </div>

              <div className="field">
                <label htmlFor="ai-simple-emb">去重向量模型（Embedding Model，选填）</label>
                <input
                  id="ai-simple-emb"
                  className="input mono"
                  placeholder="留空或上游不支持 /embeddings 时自动使用本地中文向量"
                  value={simpleEmbeddingModel}
                  onChange={(e) => setSimpleEmbeddingModel(e.target.value)}
                />
              </div>
            </div>

            {settings?.simple_has_api_key && (
              <label className="checkbox-row">
                <input
                  type="checkbox"
                  checked={clearSimpleKey}
                  onChange={(e) => {
                    setClearSimpleKey(e.target.checked);
                    if (e.target.checked) setSimpleApiKey('');
                  }}
                />
                <span>保存时清除已保存的简易模式 API Key</span>
              </label>
            )}
          </div>
        ) : (
          <div className="settings-role-grid">
            {advancedRoles.map((role) => (
              <div key={role.id} className="settings-role-card stack">
                <div className="row-between">
                  <div>
                    <div className="settings-role-title">{role.title}</div>
                    <div className="settings-role-sub">{role.subtitle}</div>
                  </div>
                  {role.view?.has_api_key ? (
                    <Badge tone="emerald">
                      已配置: {role.view.api_key_masked || '已加密'}
                    </Badge>
                  ) : (
                    <Badge tone={role.optional ? 'slate' : 'amber'}>
                      {role.optional ? '选填未配置' : '未配置密钥'}
                    </Badge>
                  )}
                </div>

                <div className="field">
                  <label htmlFor={`role-url-${role.id}`}>Base URL</label>
                  <input
                    id={`role-url-${role.id}`}
                    className="input mono"
                    placeholder="https://api.openai.com/v1"
                    value={role.state.base_url}
                    onChange={(e) =>
                      role.setState((prev) => ({ ...prev, base_url: e.target.value }))
                    }
                  />
                </div>

                <div className="field">
                  <label htmlFor={`role-model-${role.id}`}>模型名称（Model）</label>
                  <input
                    id={`role-model-${role.id}`}
                    className="input mono"
                    placeholder={role.optional ? '选填图像模型名称' : '例如：gpt-4o-mini'}
                    value={role.state.model}
                    onChange={(e) =>
                      role.setState((prev) => ({ ...prev, model: e.target.value }))
                    }
                  />
                </div>

                <div className="field">
                  <label htmlFor={`role-key-${role.id}`}>
                    API Key（换地址后不会沿用原密钥）
                  </label>
                  <input
                    id={`role-key-${role.id}`}
                    type="password"
                    autoComplete="off"
                    className="input mono"
                    placeholder={
                      role.view?.has_api_key
                        ? '输入新密钥以替换...'
                        : '请输入 sk-...'
                    }
                    value={role.state.api_key}
                    onChange={(e) =>
                      role.setState((prev) => ({
                        ...prev,
                        api_key: e.target.value,
                        clear_api_key: e.target.value ? false : prev.clear_api_key,
                      }))
                    }
                  />
                </div>

                {role.view?.has_api_key && (
                  <label className="checkbox-row">
                    <input
                      type="checkbox"
                      checked={role.state.clear_api_key}
                      onChange={(e) =>
                        role.setState((prev) => ({
                          ...prev,
                          clear_api_key: e.target.checked,
                          api_key: e.target.checked ? '' : prev.api_key,
                        }))
                      }
                    />
                    <span>保存时清除该角色已保存密钥</span>
                  </label>
                )}
              </div>
            ))}
          </div>
        )}

        {aiTestResult && (
          <div
            className={`ai-test-result ${
              aiTestResult.ok ? 'ai-test-ok' : 'ai-test-fail'
            }`}
          >
            <div className="row-between">
              <div className="row" style={{ gap: 8 }}>
                {aiTestResult.ok ? (
                  <CheckCircle2 size={16} color="var(--emerald)" />
                ) : (
                  <XCircle size={16} color="var(--rose)" />
                )}
                <strong>
                  {aiTestResult.ok
                    ? '连接测试通过'
                    : `连接测试失败 · ${formatAiTestErrorCode(aiTestResult.error_code)}`}
                </strong>
              </div>
              <div className="row" style={{ gap: 6 }}>
                <Badge tone={aiTestResult.ok ? 'emerald' : 'rose'}>
                  耗时 {aiTestResult.latency_ms} ms
                </Badge>
                {aiTestResult.model && (
                  <Badge tone="slate">{aiTestResult.model}</Badge>
                )}
              </div>
            </div>
            <div className="ai-test-message">{aiTestResult.message}</div>
          </div>
        )}

        <div className="row-between">
          <span className="panel-subtitle" style={{ margin: 0 }}>
            「测试连接」将直接校验当前表单填写的候选配置（未填写新密钥时使用已保存密钥），不会自动覆盖本地设置。
          </span>
          <div className="row">
            <button
              className="btn"
              disabled={busyKey !== null}
              onClick={() => void handleTestAiConnection()}
              type="button"
            >
              <Plug size={14} />
              {busyKey === 'test-ai' ? '测试连接中...' : '测试连接'}
            </button>
            <button
              className="btn btn-accent"
              disabled={busyKey !== null}
              onClick={() => void handleSaveSettings('系统设置已保存（密钥已加密存储）。')}
              type="button"
            >
              <Save size={14} />
              {busyKey === 'save-settings' ? '保存中...' : '保存设置'}
            </button>
          </div>
        </div>
      </section>

      {/* Section 2: External Antidetect Browsers & Runtime Environment */}
      <section className="panel stack">
        <div className="panel-header" style={{ marginBottom: 0 }}>
          <div>
            <div className="row" style={{ gap: 8 }}>
              <Globe size={17} />
              <h2 className="panel-title">外部指纹浏览器与运行环境</h2>
            </div>
            <p className="panel-subtitle">
              配置 AdsPower、BitBrowser 本地控制 API 地址、本机浏览器路径覆盖以及环境预检出口探针。
            </p>
          </div>
          <button
            className="btn btn-primary"
            disabled={busyKey !== null}
            onClick={() => void handleSaveSettings('外部指纹浏览器与运行环境配置已保存。')}
            type="button"
          >
            <Save size={14} />
            保存运行环境设置
          </button>
        </div>

        <div className="grid-2">
          <div className="field">
            <label htmlFor="env-adspower">AdsPower 本地 API 地址</label>
            <input
              id="env-adspower"
              className="input mono"
              placeholder="http://127.0.0.1:50325"
              value={adspowerUrl}
              onChange={(e) => setAdspowerUrl(e.target.value)}
            />
          </div>

          <div className="field">
            <label htmlFor="env-bitbrowser">BitBrowser 本地 API 地址</label>
            <input
              id="env-bitbrowser"
              className="input mono"
              placeholder="http://127.0.0.1:54345"
              value={bitbrowserUrl}
              onChange={(e) => setBitbrowserUrl(e.target.value)}
            />
          </div>
        </div>

        <div className="grid-2">
          <div className="field">
            <label htmlFor="env-browser-path">
              可选本机 Chrome / Edge 路径覆盖（内置浏览器模式）
            </label>
            <input
              id="env-browser-path"
              className="input mono"
              placeholder="留空则自动探测系统已安装的 Chrome 或 Edge 可执行文件"
              value={browserExecutablePath}
              onChange={(e) => setBrowserExecutablePath(e.target.value)}
            />
          </div>

          <div className="field">
            <label htmlFor="env-probe-url">环境预检出口探针 URL</label>
            <input
              id="env-probe-url"
              className="input mono"
              placeholder="https://ipinfo.io/json"
              value={preflightProbeUrl}
              onChange={(e) => setPreflightProbeUrl(e.target.value)}
            />
          </div>
        </div>
      </section>

      {/* Section 3: Declarative Signed Adapter Packs */}
      <section className="panel stack">
        <div className="panel-header" style={{ marginBottom: 0 }}>
          <div>
            <div className="row" style={{ gap: 8 }}>
              <ShieldCheck size={17} />
              <h2 className="panel-title">平台规则包（Adapter Pack）热更新与回滚</h2>
              {adapterPack && <AdapterPackStatusBadge status={adapterPack.status} />}
              {adapterPack && (
                <Badge tone={adapterPack.signature_verified ? 'emerald' : 'rose'}>
                  {adapterPack.signature_verified ? 'Ed25519 验签通过' : '签名未校验'}
                </Badge>
              )}
            </div>
            <p className="panel-subtitle">
              仅接受经内置 Ed25519 公钥验签通过的纯声明式 JSON 选择器规则包，严禁执行任何远程脚本；连续金丝雀探针选择器失效达到阈值时将自动回滚。
            </p>
          </div>

          <button
            className="btn btn-danger"
            disabled={busyKey !== null || !canRollback}
            onClick={() => void handleRollbackPack()}
            title={
              canRollback
                ? '立即回滚至上一个已验证稳定版本或内置基线'
                : '当前已运行于内置基线且无历史可回滚版本'
            }
            type="button"
          >
            <RotateCcw size={14} />
            {busyKey === 'rollback-pack' ? '回滚中...' : '一键回滚至上一稳定版本'}
          </button>
        </div>

        <div className="metric-grid">
          <div className="metric-card">
            <div className="metric-label">当前生效版本</div>
            <div className="metric-value mono">
              {adapterPack ? `v${adapterPack.active_version}` : '—'}
            </div>
          </div>
          <div className="metric-card">
            <div className="metric-label">内置离线基线版本</div>
            <div className="metric-value mono">
              {adapterPack ? `v${adapterPack.bundled_baseline_version}` : '—'}
            </div>
          </div>
          <div className="metric-card">
            <div className="metric-label">上一稳定版本</div>
            <div className="metric-value mono">
              {adapterPack?.previous_known_good_version
                ? `v${adapterPack.previous_known_good_version}`
                : '内置基线'}
            </div>
          </div>
          <div className="metric-card">
            <div className="metric-label">连续 selector_broken 计数</div>
            <div className="metric-value mono">
              {adapterPack
                ? `${adapterPack.consecutive_selector_broken} / ${adapterPack.rollback_threshold}`
                : '—'}
            </div>
          </div>
        </div>

        <div className="grid-2">
          <div className="settings-role-card stack">
            <div>
              <div className="settings-role-title">远端 Manifest 更新源</div>
              <div className="settings-role-sub">
                可配置私有或官方只读规则包 Manifest 地址，手动触发拉取并校验 Ed25519 签名。
              </div>
            </div>

            <div className="field">
              <label htmlFor="pack-manifest-url">Manifest 更新源 URL</label>
              <input
                id="pack-manifest-url"
                className="input mono"
                placeholder="https://example.com/adapter-packs/xiaohongshu-latest.json"
                value={manifestUrl}
                onChange={(e) => setManifestUrl(e.target.value)}
              />
            </div>

            <div className="row">
              <button
                className="btn btn-sm"
                disabled={busyKey !== null}
                onClick={() => void handleSaveSettings('规则包 Manifest 更新源 URL 已保存。')}
                type="button"
              >
                <Save size={13} />
                保存更新源
              </button>
              <button
                className="btn btn-sm btn-primary"
                disabled={busyKey !== null}
                onClick={() => void handleCheckRemoteUpdate()}
                type="button"
              >
                <Download size={13} />
                {busyKey === 'check-update' ? '检查更新中...' : '检查远端更新'}
              </button>
            </div>
          </div>

          <div className="settings-role-card stack">
            <div className="row-between">
              <div>
                <div className="settings-role-title">本地签名规则包离线导入</div>
                <div className="settings-role-sub">
                  选择 `.json` 签名包文件或粘贴完整 SignedAdapterPackEnvelope JSON 内容。
                </div>
              </div>
              <label className="btn btn-sm" style={{ cursor: 'pointer' }}>
                <Upload size={13} />
                选择 JSON 文件
                <input
                  type="file"
                  accept=".json,application/json"
                  style={{ display: 'none' }}
                  onChange={(e) => void handleImportFileChange(e)}
                />
              </label>
            </div>

            {importFileName && (
              <div className="mono" style={{ fontSize: 11, color: 'var(--emerald)' }}>
                已加载文件：{importFileName}
              </div>
            )}

            <textarea
              className="textarea mono"
              style={{ minHeight: 92 }}
              placeholder='{"key_id": "...", "signature_base64": "...", "payload": { ... }}'
              value={importJsonText}
              onChange={(e) => setImportJsonText(e.target.value)}
            />

            <div className="row">
              <button
                className="btn btn-sm btn-accent"
                disabled={busyKey !== null || !importJsonText.trim()}
                onClick={() => void handleImportLocalPack()}
                type="button"
              >
                <ShieldCheck size={13} />
                {busyKey === 'import-pack' ? '验签导入中...' : '验签并导入规则包'}
              </button>
              {importJsonText && (
                <button
                  className="btn btn-sm"
                  disabled={busyKey !== null}
                  onClick={() => {
                    setImportJsonText('');
                    setImportFileName(null);
                  }}
                  type="button"
                >
                  清空
                </button>
              )}
            </div>
          </div>
        </div>

        <div className="stack" style={{ gap: 8 }}>
          <div className="row-between">
            <strong>规则包版本历史（{adapterPack?.history.length ?? 0}）</strong>
            {adapterPack?.updated_at && (
              <span className="mono" style={{ fontSize: 11, color: 'var(--ink-muted)' }}>
                最近更新时间：{adapterPack.updated_at}
              </span>
            )}
          </div>

          {!adapterPack || adapterPack.history.length === 0 ? (
            <div className="empty-state">暂无规则包版本历史记录。</div>
          ) : (
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>版本号</th>
                    <th>状态</th>
                    <th>签名密钥 ID</th>
                    <th>Ed25519 验签</th>
                    <th>激活时间</th>
                  </tr>
                </thead>
                <tbody>
                  {adapterPack.history.map((item, idx) => (
                    <tr key={`${item.version}-${item.activated_at}-${idx}`}>
                      <td className="mono" style={{ fontWeight: 700 }}>
                        v{item.version}
                      </td>
                      <td>
                        <AdapterPackStatusBadge status={item.status} />
                      </td>
                      <td className="mono" style={{ fontSize: 12 }}>
                        {item.key_id}
                      </td>
                      <td>
                        <Badge tone={item.signature_verified ? 'emerald' : 'rose'}>
                          {item.signature_verified ? '已通过' : '未通过'}
                        </Badge>
                      </td>
                      <td className="mono" style={{ fontSize: 12 }}>
                        {item.activated_at}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
