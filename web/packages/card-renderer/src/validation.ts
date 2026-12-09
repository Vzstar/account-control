import {
  TEMPLATE_IDS,
  type CardKind,
  type CardRenderRequest,
  type CardSpec,
  type PersonaStyleConfig,
  type TemplateId,
} from '@account-control/shared-types';

export type ParseResult<T> =
  | { ok: true; value: T }
  | { ok: false; message: string };

const HEX_COLOR_RE = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isNonEmptyString(value: unknown): value is string {
  return typeof value === 'string' && value.trim().length > 0;
}

function parseColor(value: unknown, fallback: string, fieldName: string): ParseResult<string> {
  if (value === undefined || value === null || value === '') {
    return { ok: true, value: fallback };
  }
  if (typeof value !== 'string' || !HEX_COLOR_RE.test(value.trim())) {
    return { ok: false, message: `persona_style.${fieldName} must be a valid hex color (e.g. #1F2937)` };
  }
  return { ok: true, value: value.trim() };
}

function parsePersonaStyle(raw: unknown): ParseResult<PersonaStyleConfig> {
  if (!isRecord(raw)) {
    return { ok: false, message: 'persona_style must be an object' };
  }
  const primary = parseColor(raw.primary_color, '#1F2937', 'primary_color');
  if (!primary.ok) return primary;
  const accent = parseColor(raw.accent_color, '#E11D48', 'accent_color');
  if (!accent.ok) return accent;
  const background = parseColor(raw.background_color, '#FFFDF9', 'background_color');
  if (!background.ok) return background;

  const badgeRaw = raw.badge_text;
  if (badgeRaw !== undefined && typeof badgeRaw !== 'string') {
    return { ok: false, message: 'persona_style.badge_text must be a string' };
  }

  return {
    ok: true,
    value: {
      primary_color: primary.value,
      accent_color: accent.value,
      background_color: background.value,
      badge_text: (badgeRaw ?? '').trim(),
    },
  };
}

function parseCard(raw: unknown, index: number): ParseResult<CardSpec> {
  if (!isRecord(raw)) {
    return { ok: false, message: `cards[${index}] must be an object` };
  }

  const kind = raw.kind;
  if (kind !== 'cover' && kind !== 'body') {
    return { ok: false, message: `cards[${index}].kind must be "cover" or "body"` };
  }

  if (typeof raw.heading !== 'string') {
    return { ok: false, message: `cards[${index}].heading must be a string` };
  }

  const bulletsRaw = raw.bullets ?? [];
  if (!Array.isArray(bulletsRaw) || !bulletsRaw.every((b) => typeof b === 'string')) {
    return { ok: false, message: `cards[${index}].bullets must be an array of strings` };
  }

  const bodyRaw = raw.body ?? '';
  if (typeof bodyRaw !== 'string') {
    return { ok: false, message: `cards[${index}].body must be a string` };
  }

  const footerRaw = raw.footer ?? '';
  if (typeof footerRaw !== 'string') {
    return { ok: false, message: `cards[${index}].footer must be a string` };
  }

  const imagePathRaw = raw.image_path;
  if (
    imagePathRaw !== undefined &&
    imagePathRaw !== null &&
    typeof imagePathRaw !== 'string'
  ) {
    return { ok: false, message: `cards[${index}].image_path must be a string or null` };
  }

  const trimmedImagePath =
    typeof imagePathRaw === 'string' && imagePathRaw.trim().length > 0
      ? imagePathRaw.trim()
      : undefined;

  return {
    ok: true,
    value: {
      kind: kind as CardKind,
      heading: raw.heading,
      bullets: bulletsRaw,
      body: bodyRaw,
      footer: footerRaw,
      ...(trimmedImagePath ? { image_path: trimmedImagePath } : {}),
    },
  };
}

export function parseCardRenderRequest(raw: unknown): ParseResult<CardRenderRequest> {
  if (!isRecord(raw)) {
    return { ok: false, message: 'Request payload must be a JSON object' };
  }

  if (!isNonEmptyString(raw.rendition_id)) {
    return { ok: false, message: 'rendition_id must be a non-empty string' };
  }

  if (raw.platform !== 'xiaohongshu') {
    return { ok: false, message: `Unsupported platform "${String(raw.platform)}"; expected "xiaohongshu"` };
  }

  if (
    typeof raw.template_id !== 'string' ||
    !(TEMPLATE_IDS as readonly string[]).includes(raw.template_id)
  ) {
    return {
      ok: false,
      message: `template_id must be one of: ${TEMPLATE_IDS.join(', ')}`,
    };
  }

  const personaStyle = parsePersonaStyle(raw.persona_style);
  if (!personaStyle.ok) return personaStyle;

  if (!Array.isArray(raw.cards) || raw.cards.length === 0) {
    return { ok: false, message: 'cards must be a non-empty array' };
  }

  const cards: CardSpec[] = [];
  for (let i = 0; i < raw.cards.length; i += 1) {
    const parsedCard = parseCard(raw.cards[i], i);
    if (!parsedCard.ok) return parsedCard;
    cards.push(parsedCard.value);
  }

  if (!isNonEmptyString(raw.output_dir)) {
    return { ok: false, message: 'output_dir must be a non-empty string' };
  }

  return {
    ok: true,
    value: {
      rendition_id: raw.rendition_id.trim(),
      platform: 'xiaohongshu',
      template_id: raw.template_id as TemplateId,
      persona_style: personaStyle.value,
      cards,
      output_dir: raw.output_dir.trim(),
    },
  };
}
