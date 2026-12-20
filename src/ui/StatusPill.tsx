import type { HTMLAttributes, ReactNode } from 'react';
import type { BadgeVariant } from './Badge';
import { Badge } from './Badge';

export interface StatusPillProps extends HTMLAttributes<HTMLSpanElement> {
  status?: Exclude<BadgeVariant, 'local' | 'neutral'>;
  children: ReactNode;
}

export function StatusPill({ status = 'info', ...props }: StatusPillProps) {
  return <Badge {...props} variant={status} role="status" />;
}
