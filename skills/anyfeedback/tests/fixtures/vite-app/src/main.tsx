import { createRoot } from 'react-dom/client'
import './styles.css'
import { PageA } from './PageA'
import { PageB } from './PageB'

const Page = location.pathname.startsWith('/b') ? PageB : PageA
createRoot(document.getElementById('root')!).render(<Page />)
