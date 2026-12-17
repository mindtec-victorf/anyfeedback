import { createRoot } from 'react-dom/client'
import './styles.css'

const page = location.pathname.startsWith('/b')
  ? import('./PageB').then((m) => m.PageB)
  : import('./PageA').then((m) => m.PageA)
page.then((Page) => createRoot(document.getElementById('root')!).render(<Page />))
