import { Shell } from '@shared/Shell'
import { Scroller } from './Scroller'
import { Menu } from './Menu'

export function PageA() {
  return (
    <Shell title="Tela A">
      <Scroller />
      <Menu />
    </Shell>
  )
}
