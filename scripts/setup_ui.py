"""Shared native setup shell. All graphics are local Tk shapes."""
import sys
import tkinter as tk
from tkinter import ttk

BG, RAIL, FIELD = "#10151f", "#0b1019", "#1c2533"
TEXT, SUB, MINT = "#eff5ff", "#a2b2c8", "#72e6c0"
FONT = "Helvetica" if sys.platform == "darwin" else "DejaVu Sans"


def font(size, bold=False):
    return FONT, -size, "bold" if bold else "normal"


def label(parent, text="", size=14, color=SUB, bold=False, **kw):
    widget = tk.Label(parent, text=text, bg=parent["bg"], fg=color, font=font(size, bold),
                      justify="left", anchor="w", bd=0, padx=0, pady=0, **kw)
    return widget


def row(parent, pad=0):
    frame = tk.Frame(parent, bg=parent["bg"])
    frame.pack(fill="x", pady=pad)
    return frame


def field(parent, title, value="", secret=False, width=26):
    frame = tk.Frame(parent, bg=parent["bg"])
    frame.pack(side="left", fill="x", expand=True, padx=(0, 12))
    label(frame, title, 13, TEXT, True).pack(fill="x", pady=(0, 8))
    entry = ttk.Entry(frame, width=width, show="•" if secret else "", exportselection=False)
    entry.insert(0, value)
    entry.pack(fill="x")
    return entry


def button(parent, text, action, primary=False, **kw):
    widget = ttk.Button(parent, text=text, command=action, style="Primary.TButton" if primary else "TButton")
    widget.pack(side="left", padx=(0, 12), **kw)
    return widget


def mark(canvas, x, y, size, color):
    for i in [0, 1]:
        a = x+i*size*.43
        canvas.create_polygon(a, y+size*.22, a+size*.38, y, a+size*.38, y+size*.78,
                              a, y+size, fill=color if i else "#42a6b6")


def artwork(parent, page):
    c = tk.Canvas(parent, bg=BG, width=160, height=108, bd=0, highlightthickness=0)
    c.place(relx=1, x=-2, y=0, anchor="ne")
    for i in range(17):
        for j in range(11):
            c.create_oval(9*i, 9*j, 9*i+1, 9*j+1, outline="#223344")
    if page == "Agent":
        c.create_polygon(64, 79, 90, 79, 99, 92, 55, 92, fill="#31758a")
        c.create_rectangle(22, 13, 132, 80, fill="#173847", outline="#42a6b6", width=2)
        c.create_rectangle(28, 19, 126, 73, fill="#0e1e2a", outline="")
        mark(c, 65, 30, 30, MINT)
    else:
        for n in range(2, -1, -1):
            y = 10+n*18
            c.create_polygon(20,y+25,78,y+51,136,y+25,136,y+31,78,y+57,20,y+31,
                             fill="#277c86" if not n else "#1e445b")
            c.create_polygon(20,y+25,78,y,136,y+25,78,y+51,
                             fill=["#1a4e56","#193649","#152b40"][n],
                             outline=[MINT,"#4ebccc","#41769d"][n],width=2)
            if page=="Server":
                for k in range(3):
                    c.create_line(30+6*k,y+31+3*k,33+6*k,y+32+3*k,fill=MINT,width=2)
        if page=="Workspaces":
            mark(c, 68, 23, 21, MINT)


class Shell:
    def __init__(self, native, page=None):
        self.root = w = tk.Tk(className="Desqlo" + (page or "Setup"))
        w.title("Desqlo · Configuration")
        width, height = min(990, w.winfo_screenwidth()), min(716, w.winfo_screenheight())
        w.geometry(f"{width}x{height}")
        w.configure(bg=BG)
        w.minsize(min(840, width), min(560, height))
        style = ttk.Style()
        style.theme_use("clam")
        style.configure(".", background=BG, foreground=TEXT, font=font(14))
        style.configure("TButton", background=FIELD, borderwidth=0, padding=(16, 12),
                        font=font(13, True), focuscolor=MINT, cursor="hand2")
        style.map("TButton", background=[("pressed", "#25475a"), ("active", "#29384a")])
        style.configure("Primary.TButton", background=MINT, foreground=RAIL, focuscolor=RAIL)
        style.map("Primary.TButton", background=[("pressed","#4cb99a"),("active","#95f7dc")])
        # Aqua draws classic Tk buttons white even when a dark background is set.
        style.configure("Nav.TButton", background=RAIL, foreground=SUB, anchor="w",
                        font=font(14, True), padding=14, focuscolor=MINT)
        style.map("Nav.TButton", background=[("selected", "#173536"), ("active", "#173536")],
                  foreground=[("selected", MINT), ("active", MINT)])
        for item in ("TEntry", "TCombobox"):
            style.configure(item, padding=(12, 11), borderwidth=0, fieldbackground=FIELD,
                            foreground=TEXT, bordercolor=FIELD, lightcolor=FIELD,
                            darkcolor=FIELD, insertcolor=TEXT, arrowcolor=MINT)
            style.map(item, bordercolor=[("focus", MINT)], fieldbackground=[("readonly",FIELD)],
                      foreground=[("readonly", TEXT)])
        style.map("TCheckbutton", background=[("active", BG)])
        style.configure("TCheckbutton", indicatorbackground=FIELD, indicatorforeground=MINT)
        w.option_add("*TCombobox*Listbox.background", FIELD)
        w.option_add("*TCombobox*Listbox.foreground", TEXT)
        self.nav, self.pages = {}, {}
        self.rail = side = tk.Frame(w, bg=RAIL, width=205)
        side.pack(side="left", fill="y")
        side.pack_propagate(False)
        brand = row(side, (26, 46))
        logo = tk.Canvas(brand, width=34, height=34, bg=RAIL, highlightthickness=0)
        mark(logo, 2, 1, 31, MINT)
        logo.pack(side="left", padx=(24, 4))
        word = label(brand, "Desqlo", 23, TEXT, True)
        word.pack(side="left")
        label(side, "CONFIGURATION", 11, SUB, True).pack(anchor="w", padx=25, pady=(0, 14))
        label(side, "●   Local controls", 12, MINT).pack(side="bottom", anchor="w", padx=24, pady=26)
        main = tk.Frame(w, bg=BG)
        main.pack(fill="both", expand=True)
        self.bar = bar = row(main)
        bar.configure(height=46)
        bar.pack_propagate(False)
        if not native:
            w.overrideredirect(True)

            def drag(e):
                self.offset = (e.x_root-w.winfo_x(), e.y_root-w.winfo_y())

            def move(e):
                x = max(0, min(w.winfo_screenwidth()-w.winfo_width(), e.x_root-self.offset[0]))
                y = max(0, min(w.winfo_screenheight()-w.winfo_height(), e.y_root-self.offset[1]))
                w.geometry(f"+{x}+{y}")

            for widget in (bar, brand, word, logo):
                widget.bind("<Button-1>", drag)
                widget.bind("<B1-Motion>", move)
            for text, fn in [("×",w.destroy), ("−",self.minimize)]:
                control = tk.Button(bar, text=text, command=fn, font=font(21), fg=SUB,
                                    bg=BG, activebackground=FIELD, activeforeground=TEXT,
                                    highlightthickness=0, bd=0, cursor="hand2", width=3)
                control.pack(side="right", padx=(0, 8))
            w.bind("<Map>", lambda e: w.overrideredirect(True) if e.widget is w else None)
            w.bind("<Button-1>", lambda e: e.widget.focus_force() if isinstance(e.widget, ttk.Entry) else None, add="+")
        w.bind("<Alt-F4>", lambda e:w.destroy())
        self.canvas = c = tk.Canvas(main, bg=BG, bd=0, highlightthickness=0)
        c.pack(fill="both", expand=True)
        self.panel = tk.Frame(c, bg=BG)
        frame_id = c.create_window(0, 0, anchor="nw", window=self.panel)
        c.bind("<Configure>",lambda e:c.itemconfigure(frame_id,width=e.width))
        self.panel.bind("<Configure>",lambda e:c.configure(scrollregion=c.bbox("all")))
        for key, step in [("<Button-4>",-1),("<Button-5>",1),("<Prior>",-3),("<Next>",3)]:
            w.bind_all(key,lambda e,n=step:self.scroll(n))
        w.bind_all("<MouseWheel>",lambda e:self.scroll(-1 if e.delta>0 else 1))

    def scroll(self,n):
        if self.panel.winfo_height()>self.canvas.winfo_height():
            self.canvas.yview_scroll(n,"units")

    def minimize(self):
        self.root.overrideredirect(False)
        self.root.iconify()

    def show(self,name):
        for key, frame in self.pages.items():
            frame.pack_forget()
            self.nav[key].state(["selected" if key == name else "!selected"])
        self.pages[name].pack(fill="x", padx=40, pady=(0, 28))
        self.canvas.yview_moveto(0)

    def page(self, name, title, detail):
        index = len(self.nav)+1
        nav = ttk.Button(self.rail, text=f"0{index}     {name}", command=lambda:self.show(name),
                         style="Nav.TButton", cursor="hand2")
        nav.pack(fill="x", padx=12, pady=3)
        self.nav[name]=nav
        self.root.bind(f"<Control-Key-{index}>",lambda e:self.show(name))
        page = self.pages[name] = tk.Frame(self.panel,bg=BG)
        hero = row(page,(0,16))
        label(hero, name.upper(), 11, MINT, True).pack(anchor="w")
        label(hero, title, 29, TEXT, True).pack(anchor="w",pady=(7,8))
        label(hero, detail, 14, wraplength=395).pack(anchor="w",pady=(0,10))
        artwork(hero,name)
        return page
