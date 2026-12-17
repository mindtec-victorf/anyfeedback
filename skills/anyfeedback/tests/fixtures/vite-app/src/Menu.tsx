import { useEffect, useRef } from 'react'

export function Menu() {
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (location.search.includes('popover')) ref.current?.showPopover()
  }, [])
  return (
    <>
      <button popoverTarget="menu">Abrir menu</button>
      <div id="menu" ref={ref} popover="auto">Menu aberto</div>
    </>
  )
}
