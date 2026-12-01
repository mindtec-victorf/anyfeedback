ROWS = [
    ("Jane Example", "jane@example.com", "Northwind Demo", "active", "$12,400"),
    ("John Sample", "john@example.com", "Contoso Test", "trial", "$3,150"),
    ("Mary Placeholder", "mary@example.com", "Fabrikam Mock", "active", "$8,720"),
    ("Sam Fictional", "sam@example.com", "Initech Sample", "churned", "$0"),
    ("Lee Madeup", "lee@example.com", "Globex Fake", "active", "$21,980"),
    ("Pat Nobody", "pat@example.com", "Umbrella Test", "trial", "$1,200"),
]
BADGE = {"active": ("#e7f7ee", "#127a44"), "trial": ("#fff4e0", "#a35d00"), "churned": ("#f1f1f1", "#6b6b6b")}


def screen(badges: bool) -> str:
    """Return the self-contained HTML of the demo "Acme CRM · Customers" screen, with the status column as plain text or as colored badges."""
    def status(s: str) -> str:
        if not badges:
            return f'<td class="st">{s}</td>'
        bg, fg = BADGE[s]
        return f'<td class="st"><span style="background:{bg};color:{fg};padding:3px 10px;border-radius:999px;font-weight:600;font-size:12px;text-transform:capitalize">{s}</span></td>'
    rows = "".join(f"<tr><td><b>{n}</b><br><small>{e}</small></td><td>{c}</td>{status(s)}<td class=\"num\">{v}</td></tr>" for n, e, c, s, v in ROWS)
    return f"""<!doctype html><html><head><meta charset="utf-8"><style>
body {{ margin: 0; font: 14px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif; color: #1f2933; background: #f7f8fa; }}
.app {{ display: flex; min-height: 560px; }}
nav {{ width: 180px; background: #1f2340; color: #c9cde8; padding: 18px 14px; }}
nav b {{ color: #fff; font-size: 16px; display: block; margin-bottom: 22px; }}
nav a {{ display: block; padding: 8px 10px; border-radius: 6px; margin-bottom: 4px; }}
nav a.on {{ background: #343a66; color: #fff; }}
main {{ flex: 1; padding: 22px 26px; }}
.head {{ display: flex; align-items: center; gap: 10px; margin-bottom: 16px; }}
h1 {{ font-size: 20px; margin: 0; flex: 1; }}
input {{ border: 1px solid #d5d9e0; border-radius: 6px; padding: 8px 10px; width: 200px; font: inherit; }}
button {{ border: 0; background: #4f46e5; color: #fff; border-radius: 6px; padding: 9px 14px; font: 600 13px system-ui, sans-serif; }}
table {{ width: 100%; border-collapse: collapse; background: #fff; border-radius: 8px; overflow: hidden; box-shadow: 0 1px 2px rgba(0,0,0,.06); }}
th {{ text-align: left; font-size: 12px; text-transform: uppercase; letter-spacing: .04em; color: #6b7480; padding: 10px 14px; border-bottom: 1px solid #e8eaee; }}
td {{ padding: 10px 14px; border-bottom: 1px solid #f0f1f4; }}
small {{ color: #7b8490; }}
.num {{ text-align: right; font-variant-numeric: tabular-nums; }}
</style></head><body><div class="app">
<nav><b>Acme CRM</b><a>Dashboard</a><a class="on">Customers</a><a>Deals</a><a>Reports</a></nav>
<main><div class="head"><h1>Customers</h1><input placeholder="Search customers"><button>+ New customer</button></div>
<table><thead><tr><th>Name</th><th>Company</th><th class="sh">Status</th><th class="num">Revenue</th></tr></thead><tbody>{rows}</tbody></table>
</main></div></body></html>"""
