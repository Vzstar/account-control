import { h, type SatoriNode } from '../vnode.js';
import {
  buildCardShell,
  formatPageCounter,
  padIndex,
  withAlpha,
  type TemplateRenderContext,
} from './shared.js';

export function renderChecklistCard(ctx: TemplateRenderContext): SatoriNode {
  const { card, cardIndex, totalCards, style, image } = ctx;
  const isCover = card.kind === 'cover';
  const subtleBorder = withAlpha(style.primary_color, 0.14);
  const mutedText = withAlpha(style.primary_color, 0.68);
  const softTint = withAlpha(style.accent_color, 0.08);
  const cardSurface = '#FFFFFF';
  const badgeLabel = style.badge_text || '实用清单';

  const topHeader = h(
    'div',
    {
      style: {
        display: 'flex',
        flexDirection: 'row',
        justifyContent: 'space-between',
        alignItems: 'center',
        borderBottom: `2px solid ${subtleBorder}`,
        paddingBottom: 18,
      },
    },
    h(
      'div',
      {
        style: {
          display: 'flex',
          flexDirection: 'row',
          alignItems: 'center',
          gap: 12,
        },
      },
      h('div', {
        style: {
          width: 14,
          height: 14,
          backgroundColor: style.accent_color,
          borderRadius: 3,
        },
      }),
      h(
        'span',
        {
          style: {
            fontSize: 24,
            fontWeight: 700,
            color: style.primary_color,
            letterSpacing: 1,
          },
        },
        badgeLabel
      )
    ),
    h(
      'div',
      {
        style: {
          display: 'flex',
          paddingTop: 6,
          paddingBottom: 6,
          paddingLeft: 16,
          paddingRight: 16,
          borderRadius: 999,
          backgroundColor: softTint,
          color: style.accent_color,
          fontSize: 22,
          fontWeight: 700,
        },
      },
      isCover ? 'CHECKLIST' : formatPageCounter(cardIndex, totalCards)
    )
  );

  const mediaFrame = image
    ? h(
        'div',
        {
          style: {
            display: 'flex',
            width: 872,
            height: isCover ? 340 : 250,
            borderRadius: 16,
            overflow: 'hidden',
            border: `1px solid ${subtleBorder}`,
            marginTop: 22,
          },
        },
        h('img', {
          src: image.dataUri,
          width: 872,
          height: isCover ? 340 : 250,
          style: {
            width: 872,
            height: isCover ? 340 : 250,
            objectFit: 'cover',
          },
        })
      )
    : null;

  const headingBlock = h(
    'div',
    {
      style: {
        display: 'flex',
        flexDirection: 'column',
        marginTop: isCover ? 28 : 22,
      },
    },
    h(
      'div',
      {
        style: {
          fontSize: isCover ? 56 : 44,
          fontWeight: 700,
          lineHeight: 1.24,
          color: style.primary_color,
        },
      },
      card.heading
    ),
    card.body
      ? h(
          'div',
          {
            style: {
              marginTop: 16,
              fontSize: isCover ? 27 : 25,
              fontWeight: 400,
              lineHeight: 1.52,
              color: mutedText,
            },
          },
          card.body
        )
      : null
  );

  const checklistRows =
    card.bullets.length > 0
      ? h(
          'div',
          {
            style: {
              display: 'flex',
              flexDirection: 'column',
              gap: 14,
              marginTop: 24,
            },
          },
          ...card.bullets.map((bullet, idx) =>
            h(
              'div',
              {
                style: {
                  display: 'flex',
                  flexDirection: 'row',
                  alignItems: 'flex-start',
                  gap: 18,
                  paddingTop: 18,
                  paddingBottom: 18,
                  paddingLeft: 20,
                  paddingRight: 20,
                  backgroundColor: cardSurface,
                  borderRadius: 14,
                  border: `1px solid ${subtleBorder}`,
                },
              },
              h(
                'div',
                {
                  style: {
                    width: 38,
                    height: 38,
                    borderRadius: 8,
                    backgroundColor: style.accent_color,
                    color: '#FFFFFF',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                    fontSize: 20,
                    fontWeight: 700,
                    flexShrink: 0,
                    marginTop: 2,
                  },
                },
                padIndex(idx)
              ),
              h(
                'div',
                {
                  style: {
                    display: 'flex',
                    flex: 1,
                    fontSize: isCover ? 26 : 27,
                    fontWeight: 400,
                    lineHeight: 1.44,
                    color: style.primary_color,
                  },
                },
                bullet
              )
            )
          )
        )
      : null;

  const footerRow = h(
    'div',
    {
      style: {
        display: 'flex',
        flexDirection: 'row',
        justifyContent: 'space-between',
        alignItems: 'center',
        borderTop: `1px solid ${subtleBorder}`,
        paddingTop: 16,
        marginTop: 20,
      },
    },
    h(
      'div',
      {
        style: {
          fontSize: 21,
          fontWeight: 400,
          color: mutedText,
        },
      },
      card.footer || `${badgeLabel} · 建议收藏对照执行`
    ),
    h(
      'div',
      {
        style: {
          fontSize: 21,
          fontWeight: 700,
          color: style.accent_color,
        },
      },
      formatPageCounter(cardIndex, totalCards)
    )
  );

  return buildCardShell({
    backgroundColor: style.background_color,
    backgroundOverlay: [
      h('div', {
        style: {
          position: 'absolute',
          left: 0,
          top: 0,
          width: 1080,
          height: 16,
          backgroundColor: style.accent_color,
        },
      }),
    ],
    children: [
      h(
        'div',
        {
          style: {
            display: 'flex',
            flexDirection: 'column',
          },
        },
        topHeader,
        mediaFrame,
        headingBlock,
        checklistRows
      ),
      footerRow,
    ],
  });
}
