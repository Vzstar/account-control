export type SatoriChild = SatoriNode | string | number | boolean | null | undefined;

export interface SatoriNode {
  type: string;
  props: Record<string, unknown> & {
    style?: Record<string, string | number | undefined>;
    children?: SatoriChild | SatoriChild[];
  };
}

export function h(
  type: string,
  props: Record<string, unknown> | null,
  ...children: SatoriChild[]
): SatoriNode {
  const flatChildren = children.flat().filter(
    (child): child is SatoriNode | string | number =>
      child !== null && child !== undefined && child !== false && child !== true
  );

  const normalizedProps: SatoriNode['props'] = {
    ...(props ?? {}),
  };

  if (flatChildren.length === 1) {
    normalizedProps.children = flatChildren[0];
  } else if (flatChildren.length > 1) {
    normalizedProps.children = flatChildren;
  }

  return {
    type,
    props: normalizedProps,
  };
}
