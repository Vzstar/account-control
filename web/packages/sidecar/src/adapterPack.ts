import type {
  AdapterPack,
  AdapterPackChallengeSelectors,
  AdapterPackEndpoints,
  AdapterPackErrorSignatures,
  AdapterPackOptionalSelectors,
  AdapterPackRequiredSelectors,
  RunnerErrorCode,
} from '@account-control/shared-types';
import type { Locator, Page } from 'playwright-core';

export const DEFAULT_XHS_ADAPTER_PACK: AdapterPack = {
  platform: 'xiaohongshu',
  version: '2026.01.0-baseline',
  min_core_version: '0.1.0',
  published_at: '2026-01-01T00:00:00Z',
  endpoints: {
    home_path: '/new/home',
    login_path: '/login',
    publish_image_path: '/publish/publish?target=image',
    draft_box_path: '/new/note-manager?tab=draft',
    user_info_api: '/api/galaxy/user/info',
    media_upload_api: '/api/galaxy/creator/media/upload',
    save_draft_api: '/api/galaxy/creator/note/draft',
    list_drafts_api: '/api/galaxy/creator/note/drafts',
  },
  required_selectors: {
    upload_input: [
      "input[data-testid='xhs-image-upload']",
      "input.upload-input[type='file']",
      "input[type='file'][accept*='image']",
    ],
    title_input: [
      "input[data-testid='xhs-title-input']",
      "input.d-text[placeholder*='标题']",
      "input[placeholder*='填写标题']",
    ],
    body_editor: [
      "[data-testid='xhs-body-editor']",
      '#post-textarea',
      ".ql-editor[contenteditable='true']",
      "textarea[name='body']",
    ],
    ai_disclosure: [
      "input[data-testid='xhs-ai-disclosure']",
      "[data-testid='xhs-ai-disclosure'] input[type='checkbox']",
      ".ai-disclosure-toggle input[type='checkbox']",
    ],
    save_draft_button: [
      "button[data-testid='xhs-save-draft-btn']",
      "button:has-text('暂存离开')",
      "button:has-text('存草稿')",
    ],
  },
  optional_selectors: {
    hashtag_input: ["input[data-testid='xhs-hashtag-input']"],
    idempotency_input: ["input[data-testid='xhs-idempotency-key']"],
    uploaded_image_item: [
      "[data-testid='uploaded-image-item']",
      '.img-preview-area .img-item',
      '.upload-success',
    ],
    draft_saved_id: ["[data-testid='xhs-draft-saved-id']"],
    draft_item: ["[data-testid='xhs-draft-item']", '.note-manager-list .draft-item'],
  },
  challenge_selectors: {
    captcha_required: [
      "[data-testid='xhs-captcha-challenge']",
      '.captcha-container',
      '#captcha',
      '.red-captcha',
    ],
    account_risk: ["[data-testid='xhs-account-risk']", '.account-risk-banner'],
    auth_expired: ["[data-testid='xhs-login-form']", '.login-box', '.qrcode-login'],
  },
  error_signatures: {
    captcha_url_markers: ['captcha', 'verify', 'slider', 'redcaptcha'],
    captcha_text_markers: [
      '安全验证',
      '滑块验证',
      '人机验证',
      '请完成安全验证',
      'captcha_required',
      'captcha verification',
    ],
    captcha_api_codes: [300011, 461],
    risk_url_markers: ['account-risk', '/risk', '/ban', '/restrict', '/appeal'],
    risk_text_markers: ['账号异常', '账号已被限制', '风控限制', '禁止发布', 'account_risk'],
    risk_api_codes: [300012, 40310],
    auth_url_markers: ['/login', '/website-login', '/signin'],
    auth_text_markers: ['扫码登录', '短信登录', '登录已过期', '请重新登录', 'auth_expired'],
    auth_api_codes: [-100, 401, 10001],
  },
};

export interface CreatorEndpoints {
  base_url: string;
  home_url: string;
  login_url: string;
  publish_image_url: string;
  draft_box_url: string;
  user_info_api: string;
  media_upload_api: string;
  save_draft_api: string;
  list_drafts_api: string;
  save_draft_api_path: string;
}

export interface MatchedLocator {
  locator: Locator;
  selector: string;
  count: number;
}

function pickNonEmptyString(candidate: unknown, fallback: string): string {
  if (typeof candidate === 'string' && candidate.trim().length > 0) {
    return candidate.trim();
  }
  return fallback;
}

function pickStringArray(candidate: unknown, fallback: readonly string[]): string[] {
  if (!Array.isArray(candidate)) {
    return [...fallback];
  }
  const cleaned = candidate
    .filter((item): item is string => typeof item === 'string')
    .map((item) => item.trim())
    .filter((item) => item.length > 0);
  return cleaned.length > 0 ? cleaned : [...fallback];
}

function pickNumberArray(candidate: unknown, fallback: readonly number[]): number[] {
  if (!Array.isArray(candidate)) {
    return [...fallback];
  }
  const cleaned = candidate.filter(
    (item): item is number => typeof item === 'number' && Number.isFinite(item)
  );
  return cleaned.length > 0 ? cleaned : [...fallback];
}

function mergeEndpoints(
  raw: Partial<AdapterPackEndpoints> | undefined,
  base: AdapterPackEndpoints
): AdapterPackEndpoints {
  return {
    home_path: pickNonEmptyString(raw?.home_path, base.home_path),
    login_path: pickNonEmptyString(raw?.login_path, base.login_path),
    publish_image_path: pickNonEmptyString(raw?.publish_image_path, base.publish_image_path),
    draft_box_path: pickNonEmptyString(raw?.draft_box_path, base.draft_box_path),
    user_info_api: pickNonEmptyString(raw?.user_info_api, base.user_info_api),
    media_upload_api: pickNonEmptyString(raw?.media_upload_api, base.media_upload_api),
    save_draft_api: pickNonEmptyString(raw?.save_draft_api, base.save_draft_api),
    list_drafts_api: pickNonEmptyString(raw?.list_drafts_api, base.list_drafts_api),
  };
}

function mergeRequiredSelectors(
  raw: Partial<AdapterPackRequiredSelectors> | undefined,
  base: AdapterPackRequiredSelectors
): AdapterPackRequiredSelectors {
  return {
    upload_input: pickStringArray(raw?.upload_input, base.upload_input),
    title_input: pickStringArray(raw?.title_input, base.title_input),
    body_editor: pickStringArray(raw?.body_editor, base.body_editor),
    ai_disclosure: pickStringArray(raw?.ai_disclosure, base.ai_disclosure),
    save_draft_button: pickStringArray(raw?.save_draft_button, base.save_draft_button),
  };
}

function mergeOptionalSelectors(
  raw: Partial<AdapterPackOptionalSelectors> | undefined,
  base: AdapterPackOptionalSelectors
): AdapterPackOptionalSelectors {
  return {
    hashtag_input: pickStringArray(raw?.hashtag_input, base.hashtag_input),
    idempotency_input: pickStringArray(raw?.idempotency_input, base.idempotency_input),
    uploaded_image_item: pickStringArray(raw?.uploaded_image_item, base.uploaded_image_item),
    draft_saved_id: pickStringArray(raw?.draft_saved_id, base.draft_saved_id),
    draft_item: pickStringArray(raw?.draft_item, base.draft_item),
  };
}

function mergeChallengeSelectors(
  raw: Partial<AdapterPackChallengeSelectors> | undefined,
  base: AdapterPackChallengeSelectors
): AdapterPackChallengeSelectors {
  return {
    captcha_required: pickStringArray(raw?.captcha_required, base.captcha_required),
    account_risk: pickStringArray(raw?.account_risk, base.account_risk),
    auth_expired: pickStringArray(raw?.auth_expired, base.auth_expired),
  };
}

function mergeErrorSignatures(
  raw: Partial<AdapterPackErrorSignatures> | undefined,
  base: AdapterPackErrorSignatures
): AdapterPackErrorSignatures {
  return {
    captcha_url_markers: pickStringArray(raw?.captcha_url_markers, base.captcha_url_markers),
    captcha_text_markers: pickStringArray(raw?.captcha_text_markers, base.captcha_text_markers),
    captcha_api_codes: pickNumberArray(raw?.captcha_api_codes, base.captcha_api_codes),
    risk_url_markers: pickStringArray(raw?.risk_url_markers, base.risk_url_markers),
    risk_text_markers: pickStringArray(raw?.risk_text_markers, base.risk_text_markers),
    risk_api_codes: pickNumberArray(raw?.risk_api_codes, base.risk_api_codes),
    auth_url_markers: pickStringArray(raw?.auth_url_markers, base.auth_url_markers),
    auth_text_markers: pickStringArray(raw?.auth_text_markers, base.auth_text_markers),
    auth_api_codes: pickNumberArray(raw?.auth_api_codes, base.auth_api_codes),
  };
}

export function resolveAdapterPack(pack?: Partial<AdapterPack> | null): AdapterPack {
  const base = DEFAULT_XHS_ADAPTER_PACK;
  if (!pack || typeof pack !== 'object') {
    return base;
  }
  return {
    platform: 'xiaohongshu',
    version: pickNonEmptyString(pack.version, base.version),
    min_core_version: pickNonEmptyString(pack.min_core_version, base.min_core_version),
    published_at: pickNonEmptyString(pack.published_at, base.published_at),
    endpoints: mergeEndpoints(pack.endpoints, base.endpoints),
    required_selectors: mergeRequiredSelectors(pack.required_selectors, base.required_selectors),
    optional_selectors: mergeOptionalSelectors(pack.optional_selectors, base.optional_selectors),
    challenge_selectors: mergeChallengeSelectors(pack.challenge_selectors, base.challenge_selectors),
    error_signatures: mergeErrorSignatures(pack.error_signatures, base.error_signatures),
  };
}

function joinEndpoint(baseUrl: string, pathOrUrl: string): string {
  if (/^https?:\/\//i.test(pathOrUrl)) {
    return pathOrUrl;
  }
  const normalizedBase = baseUrl.replace(/\/+$/, '');
  const normalizedPath = pathOrUrl.startsWith('/') ? pathOrUrl : `/${pathOrUrl}`;
  return `${normalizedBase}${normalizedPath}`;
}

function extractPathname(urlStr: string): string {
  try {
    return new URL(urlStr).pathname;
  } catch {
    return urlStr.split('?')[0] ?? urlStr;
  }
}

export function resolveCreatorEndpoints(baseUrl: string, pack: AdapterPack): CreatorEndpoints {
  const normalizedBase = baseUrl.trim().replace(/\/+$/, '');
  const ep = pack.endpoints;
  const saveDraftApi = joinEndpoint(normalizedBase, ep.save_draft_api);
  return {
    base_url: normalizedBase,
    home_url: joinEndpoint(normalizedBase, ep.home_path),
    login_url: joinEndpoint(normalizedBase, ep.login_path),
    publish_image_url: joinEndpoint(normalizedBase, ep.publish_image_path),
    draft_box_url: joinEndpoint(normalizedBase, ep.draft_box_path),
    user_info_api: joinEndpoint(normalizedBase, ep.user_info_api),
    media_upload_api: joinEndpoint(normalizedBase, ep.media_upload_api),
    save_draft_api: saveDraftApi,
    list_drafts_api: joinEndpoint(normalizedBase, ep.list_drafts_api),
    save_draft_api_path: extractPathname(saveDraftApi),
  };
}

export async function findFirstMatchingLocatorGroup(
  page: Page,
  selectors: readonly string[]
): Promise<MatchedLocator | null> {
  for (const selector of selectors) {
    const trimmed = selector.trim();
    if (!trimmed) {
      continue;
    }
    try {
      const locator = page.locator(trimmed);
      const count = await locator.count();
      if (count > 0) {
        return { locator, selector: trimmed, count };
      }
    } catch {
      continue;
    }
  }
  return null;
}

export async function findFirstMatchingLocator(
  page: Page,
  selectors: readonly string[]
): Promise<MatchedLocator | null> {
  const matched = await findFirstMatchingLocatorGroup(page, selectors);
  if (!matched) {
    return null;
  }
  return {
    locator: matched.locator.first(),
    selector: matched.selector,
    count: matched.count,
  };
}

function containsAnyMarker(haystackLower: string, markers: readonly string[]): boolean {
  for (const marker of markers) {
    if (marker.length > 0 && haystackLower.includes(marker.toLowerCase())) {
      return true;
    }
  }
  return false;
}

function extractNumericCode(payload: Record<string, unknown> | null): number | null {
  if (!payload) {
    return null;
  }
  const raw = payload.code;
  if (typeof raw === 'number' && Number.isFinite(raw)) {
    return raw;
  }
  if (typeof raw === 'string' && raw.trim().length > 0) {
    const parsed = Number(raw);
    if (Number.isFinite(parsed)) {
      return parsed;
    }
  }
  return null;
}

export function classifyApiPayload(
  status: number,
  payload: Record<string, unknown> | null,
  pack: AdapterPack
): RunnerErrorCode | null {
  const sig = pack.error_signatures;
  const errorCode =
    payload && typeof payload.error_code === 'string' ? payload.error_code.toLowerCase() : '';
  const code = extractNumericCode(payload);
  const rawMsg = payload ? (payload.msg ?? payload.message ?? '') : '';
  const msg = typeof rawMsg === 'string' ? rawMsg.toLowerCase() : String(rawMsg).toLowerCase();

  if (
    errorCode === 'captcha_required' ||
    (code !== null && sig.captcha_api_codes.includes(code)) ||
    status === 461 ||
    containsAnyMarker(msg, sig.captcha_text_markers)
  ) {
    return 'captcha_required';
  }

  if (
    errorCode === 'account_risk' ||
    (code !== null && sig.risk_api_codes.includes(code)) ||
    containsAnyMarker(msg, sig.risk_text_markers)
  ) {
    return 'account_risk';
  }

  if (
    status === 401 ||
    errorCode === 'auth_expired' ||
    (code !== null && sig.auth_api_codes.includes(code)) ||
    containsAnyMarker(msg, sig.auth_text_markers)
  ) {
    return 'auth_expired';
  }

  return null;
}

export function classifyPageSignals(
  params: {
    url: string;
    httpStatus: number | null;
    bodyText: string;
    matchedChallengeCode: RunnerErrorCode | null;
  },
  pack: AdapterPack
): RunnerErrorCode | null {
  if (params.matchedChallengeCode !== null) {
    return params.matchedChallengeCode;
  }

  const sig = pack.error_signatures;
  const lowerUrl = params.url.toLowerCase();
  const lowerBody = params.bodyText.toLowerCase();

  if (
    params.httpStatus === 461 ||
    containsAnyMarker(lowerUrl, sig.captcha_url_markers) ||
    containsAnyMarker(lowerBody, sig.captcha_text_markers)
  ) {
    return 'captcha_required';
  }

  if (
    containsAnyMarker(lowerUrl, sig.risk_url_markers) ||
    containsAnyMarker(lowerBody, sig.risk_text_markers)
  ) {
    return 'account_risk';
  }

  if (
    params.httpStatus === 401 ||
    containsAnyMarker(lowerUrl, sig.auth_url_markers) ||
    containsAnyMarker(lowerBody, sig.auth_text_markers)
  ) {
    return 'auth_expired';
  }

  return null;
}
