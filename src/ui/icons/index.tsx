import type { SVGProps } from 'react';

export type IconName = 'check' | 'close' | 'search' | 'plus' | 'refresh' | 'warning' | 'info' | 'loader' | 'arrow-left' | 'arrow-right' | 'menu';

export interface IconProps extends Omit<SVGProps<SVGSVGElement>, 'name'> {
  name: IconName;
  size?: number;
  strokeWidth?: number;
  title?: string;
}

const PATHS: Record<IconName, string[]> = {
  check: ['M5 12l4 4L19 6'],
  close: ['M6 6l12 12M18 6L6 18'],
  search: ['M10.5 18a7.5 7.5 0 1 1 0-15 7.5 7.5 0 0 1 0 15Z', 'm16 16 5 5'],
  plus: ['M12 5v14M5 12h14'],
  refresh: ['M20 11a8 8 0 0 0-14-5L4 8', 'M4 4v4h4', 'M4 13a8 8 0 0 0 14 5l2-2', 'M20 20v-4h-4'],
  warning: ['M12 9v4', 'M12 17h.01', 'm10.3 3.9-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.7-3.1l-8-14a2 2 0 0 0-3.4 0Z'],
  info: ['M12 11v5', 'M12 8h.01', 'M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0Z'],
  loader: ['M12 3v3', 'M12 18v3', 'm3 12 3 0', 'm18 12 3 0', 'm5.64 5.64 2.12 2.12', 'm16.24 16.24 2.12 2.12'],
  'arrow-left': ['M19 12H5', 'm12 19-7-7 7-7'],
  'arrow-right': ['M5 12h14', 'm12 5 7 7-7 7'],
  menu: ['M4 7h16', 'M4 12h16', 'M4 17h16'],
};

export function Icon({ name, size = 20, strokeWidth = 1.8, title, ...props }: IconProps) {
  const paths = PATHS[name];
  return (
    <svg {...props} width={size} height={size} viewBox="0 0 24 24" fill="none"
      stroke="currentColor" strokeWidth={strokeWidth} strokeLinecap="round" strokeLinejoin="round"
      focusable="false" aria-hidden={title ? undefined : true} role={title ? 'img' : undefined} aria-label={title}>
      {title && <title>{title}</title>}
      {paths.map(path => <path key={path} d={path} />)}
    </svg>
  );
}

export function IconCheck(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="check" />; }
export function IconClose(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="close" />; }
export function IconSearch(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="search" />; }
export function IconPlus(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="plus" />; }
export function IconRefresh(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="refresh" />; }
export function IconWarning(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="warning" />; }
export function IconInfo(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="info" />; }
export function IconLoader(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="loader" />; }
export function IconArrowLeft(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="arrow-left" />; }
export function IconArrowRight(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="arrow-right" />; }
export function IconMenu(props: Omit<IconProps, 'name'>) { return <Icon {...props} name="menu" />; }
