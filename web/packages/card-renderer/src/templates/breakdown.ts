import { h, type SatoriNode } from '../vnode.js';
import {
  buildCardShell,
  formatPageCounter,
  padIndex,
  withAlpha,
  type TemplateRenderContext,
} from './shared.js';

export function renderBreakdownCard(ctx: TemplateRenderContext): SatoriNode {
  const { card, cardIndex, totalCards, style, image } = ctx;
  const isCover = card.kind === 'cover';
  const borderCol = withAlpha(style.primary_color, 0.16);
  const mutedText = withAlpha(style.primary_color, 0.72);
  const tintBg = withAlpha(style.primary_color, 0.05);
  const badgeLabel = style.badge_text || '方法拆解';

  const kickerRow = h(
    'div',
    {
      style: {
        display: 'flex',
        flexDirection: 'row',
        justifyContent: 'space-between',
        alignItems: 'center',
      },
    },
    h(
      'div',
      {
        style: {
          display: 'flex',
          flexDirection: 'row',
          alignItems: 'center',
          gap: 10,
          paddingTop: 8,
          paddingBottom: 8,
          paddingLeft: 18,
          paddingRight: 18,
          borderRadius: 8,
          backgroundColor: style.primary_color,
          color: '#FFFFFF',
          fontSize: 22,
          fontWeight: 700,
        },
      },
      isCover ? `深度拆解 · ${badgeLabel}` : `STEP ${padIndex(cardIndex)}`
    ),
    h(
      'div',
      {
        style: {
          fontSize: 22,
          fontWeight: 700,
          color: mutedText,
        },
      },
      formatPageCounter(cardIndex, totalCards)
    )
  );

  const heroPanel = h(
    'div',
    {
      style: {
        display: 'flex',
        flexDirection: 'column',
        marginTop: 24,
        paddingTop: 26,
        paddingBottom: 26,
        paddingLeft: 26,
        paddingRight: 26,
        borderRadius: 16,
        backgroundColor: '#FFFFFF',
        border: `1px solid ${borderCol}`,
        borderLeft: `8px solid ${style.accent_color}`,
      },
    },
    h(
      'div',
      {
        style: {
          fontSize: isCover ? 54 : 42,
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
              fontSize: 25,
              fontWeight: 400,
              lineHeight: 1.54,
              color: mutedText,
            },
          },
          card.body
        )
      : null
  );

  const imagePanel = image
    ? h(
        'div',
        {
          style: {
            display: 'flex',
            width: 872,
            height: isCover ? 300 : 230,
            borderRadius: 14,
            overflow: 'hidden',
            border: `1px solid ${borderCol}`,
            marginTop: 20,
          },
        },
        h('img', {
          src: image.dataUri,
          width: 872,
          height: isCover ? 300 : 230,
          style: {
            width: 872,
            height: isCover ? 300 : 230,
            objectFit: 'cover',
          },
        })
      )
    : null;

  const breakdownPoints =
    card.bullets.length > 0
      ? h(
          'div',
          {
            style: {
              display: 'flex',
              flexDirection: 'column',
              gap: 14,
              marginTop: 22,
            },
          },
          ...card.bullets.map((point, idx) =>
            h(
              'div',
              {
                style: {
                  display: 'flex',
                  flexDirection: 'row',
                  alignItems: 'flex-start',
                  gap: 16,
                  paddingTop: 16,
                  paddingBottom: 16,
                  paddingLeft: 20,
                  paddingRight: 20,
                  borderRadius: 12,
                  backgroundColor: tintBg,
                },
              },
              h(
                'div',
                {
                  style: {
                    fontSize: 22,
                    fontWeight: 700,
                    color: style.accent_color,
                    minWidth: 42,
                    paddingTop: 2,
                  },
                },
                `0${idx + 1}.`
              ),
              h(
                'div',
                {
                  style: {
                    display: 'flex',
                    flex: 1,
                    fontSize: 26,
                    fontWeight: 400,
                    lineHeight: 1.46,
                    color: style.primary_color,
                  },
                },
                point
              )
            )
          )
        )
      : null;

  const footer = h(
    'div',
    {
      style: {
        display: 'flex',
        flexDirection: 'row',
        justifyContent: 'space-between',
        alignItems: 'center',
        paddingTop: 18,
        marginTop: 18,
        borderTop: `2px solid ${style.primary_color}`,
      },
    },
    h(
      'div',
      {
        style: {
          fontSize: 21,
          fontWeight: 700,
          color: style.primary_color,
        },
      },
      badgeLabel
    ),
    h(
      'div',
      {
        style: {
          fontSize: 20,
          fontWeight: 400,
          color: mutedText,
        },
      },
      card.footer || '结构化拆解 · 向左滑动继续阅读'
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
          width: 20,
          height: 1440,
          backgroundColor: style.primary_color,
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
        kickerRow,
        heroPanel,
        imagePanel,
        breakdownPoints
      ),
      footer,
    ],
  });
}
