import type { ElementType, HTMLAttributes, ReactNode, Ref } from 'react'
import type { GlassRole } from '../materials/materials'
import './Glass.css'

export interface GlassProps extends Omit<HTMLAttributes<HTMLElement>, 'role'> {
  /** Element to render. Defaults to a div. */
  as?: ElementType
  /** The chrome material role: `bar`, `side rail`, `menu`, `sheet`, `toast`, `tip` or `control`. Defaults to `menu`. */
  role?: GlassRole
  ref?: Ref<HTMLElement>
  children?: ReactNode
}

/** Glass, reserved for the navigation layer: the header, side rail, menus, drawers, toasts and the small
    lit controls inside them float above the content, so they take one of the chrome roles. The
    recipe (fill, base, blur, line, edge, shadow, radius and the fallbacks) lives once in
    materials/materials.css; this component only names the role. Content uses Surface instead, and
    one glass element never sits on another. */
export function Glass({ as: Tag = 'div', role = 'menu', className, children, ...rest }: GlassProps) {
  const cls = ['kow-glass', `kow-glass--${role}`, className].filter(Boolean).join(' ')
  return (
    <Tag className={cls} data-material={role} {...rest}>
      {children}
    </Tag>
  )
}
