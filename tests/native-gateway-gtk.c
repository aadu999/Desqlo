// In native/server-panel run rustc --edition=2021 build.rs -o /tmp/icon-build and
// CARGO_CFG_TARGET_OS=linux CARGO_CFG_TARGET_ARCH=x86_64 OUT_DIR=/tmp /tmp/icon-build
// From repository root compile with cc -include /tmp/icons.h tests/native-gateway-gtk.c $(pkg-config --cflags --libs gtk+-3.0 x11 xtst)
// Run DESQLO_PRIVATE_XVFB=1 ./a.out and repeat with argument agent only inside a private Xvfb display managed by Openbox.
// No services run. XTest clicks window controls on this disposable display.
#include "../native/server-panel/panel.c"
#include <assert.h>
#include <gdk/gdkx.h>
#include <X11/Xutil.h>
#include <X11/Xatom.h>
#include <X11/extensions/XTest.h>

static void check_identity(void){
    const char *id=is_agent?"one.desqlo.Agent":"one.desqlo.Server";
    assert(g_strcmp0(g_get_prgname(),id)==0);
    GdkWindow *native=gtk_widget_get_window(window);
    Display *display=GDK_WINDOW_XDISPLAY(native);
    Window xid=GDK_WINDOW_XID(native);
    XClassHint hint={0};
    assert(XGetClassHint(display,xid,&hint));
    assert(g_strcmp0(hint.res_class,id)==0);
    XFree(hint.res_name);
    XFree(hint.res_class);

    // Inspect what the window manager actually sees, including the role artwork.
    Atom type;
    int format;
    unsigned long count,left;
    unsigned char *property=NULL;
    assert(XGetWindowProperty(display,xid,XInternAtom(display,"_NET_WM_ICON",False),
        0,256*256+2,False,XA_CARDINAL,&type,&format,&count,&left,&property)==Success);
    assert(type==XA_CARDINAL && format==32 && count==256*256+2);
    unsigned long *pixels=(unsigned long *)property;
    assert(pixels[0]==256 && pixels[1]==256);
    GdkPixbuf *expected=gdk_pixbuf_new_from_file(is_agent?
        "packaging/linux/icons/hicolor/256x256/apps/desqlo.png":
        "packaging/linux/icons/hicolor/256x256/apps/desqlo-server.png",NULL);
    assert(expected && gdk_pixbuf_get_width(expected)==256 && gdk_pixbuf_get_height(expected)==256);
    int opaque=0;
    for(int y=0;y<256;y++)for(int x=0;x<256;x++){
        const guchar *p=gdk_pixbuf_get_pixels(expected)+y*gdk_pixbuf_get_rowstride(expected)
            +x*gdk_pixbuf_get_n_channels(expected);
        if(gdk_pixbuf_get_has_alpha(expected) && p[3]!=255)continue;
        assert((guint32)pixels[2+y*256+x]==(0xff000000u|(p[0]<<16)|(p[1]<<8)|p[2]));
        opaque++;
    }
    assert(opaque>100);
    XFree(property);
    g_object_unref(expected);
}

static void check_sidebar(cairo_surface_t *surface){
    cairo_surface_flush(surface);
    for(int i=0;i<=page;i++){
        GtkWidget *box=gtk_bin_get_child(GTK_BIN(nav[i]));
        GList *children=gtk_container_get_children(GTK_CONTAINER(box));
        GtkWidget *glyph=GTK_WIDGET(children->data);
        g_list_free(children);
        assert(gtk_widget_get_mapped(glyph));
        gint x,y;
        assert(gtk_widget_translate_coordinates(glyph,window,0,0,&x,&y));
        int w=gtk_widget_get_allocated_width(glyph),h=gtk_widget_get_allocated_height(glyph);
        assert(x>=0 && y>=0 && x+w<=cairo_image_surface_get_width(surface)
            && y+h<=cairo_image_surface_get_height(surface));
        int painted=0;
        for(int j=y;j<y+h;j++){
            guint32 *row=(guint32 *)(cairo_image_surface_get_data(surface)+j*cairo_image_surface_get_stride(surface));
            for(int k=x;k<x+w;k++)if((row[k]&255)>160 && ((row[k]>>8)&255)>145)painted++;
        }
        assert(painted>8);
    }
}

static void check_controls(cairo_surface_t *surface,const char *maximize_name){
    assert(GTK_IS_HEADER_BAR(gtk_window_get_titlebar(GTK_WINDOW(window))));
    GtkWidget *items[]={window_logo,window_minimize,window_maximize,window_close};
    const char *names[]={NULL,"Minimize",maximize_name,"Close"};
    for(guint i=0;i<G_N_ELEMENTS(items);i++){
        GtkWidget *item=items[i];
        assert(gtk_widget_get_mapped(item) && gtk_widget_is_sensitive(item));
        if(names[i])assert(!g_strcmp0(atk_object_get_name(gtk_widget_get_accessible(item)),names[i]));
        gint x,y;
        assert(gtk_widget_translate_coordinates(item,window,0,0,&x,&y));
        int w=gtk_widget_get_allocated_width(item),h=gtk_widget_get_allocated_height(item);
        assert(x>=0 && y>=0 && x+w<=cairo_image_surface_get_width(surface)
            && y+h<=cairo_image_surface_get_height(surface));
        // Count bright interior pixels only, excluding borders.
        int painted=0;
        for(int j=y+3;j<y+h-3;j++){
            guint32 *row=(guint32 *)(cairo_image_surface_get_data(surface)+j*cairo_image_surface_get_stride(surface));
            for(int k=x+3;k<x+w-3;k++)if(MAX((row[k]>>16)&255,(row[k]>>8)&255)>155)painted++;
        }
        assert(painted>5);
    }
}

static void click_control(GtkWidget *button){
    GdkWindow *native=gtk_widget_get_window(window);
    Display *display=GDK_WINDOW_XDISPLAY(native);
    gint x,y,ox,oy;
    assert(gtk_widget_translate_coordinates(button,window,
        gtk_widget_get_allocated_width(button)/2,gtk_widget_get_allocated_height(button)/2,&x,&y));
    gdk_window_get_origin(native,&ox,&oy);
    assert(XTestFakeMotionEvent(display,-1,ox+x,oy+y,CurrentTime));
    assert(XTestFakeButtonEvent(display,1,True,CurrentTime));
    assert(XTestFakeButtonEvent(display,1,False,CurrentTime));
    XSync(display,False);
}

static int submitted, step, transition;
static gboolean destroyed;
static void on_destroy(GtkWidget *widget,gpointer data){destroyed=TRUE;}

void perform(void *data, int n, const char **args){
    assert(n==1 && strcmp(args[0],"8091")==0);
    submitted++;
}
static void capture(const char *path){
    check_identity();
    cairo_surface_t *surface=cairo_image_surface_create(CAIRO_FORMAT_ARGB32,
        gtk_widget_get_allocated_width(window),gtk_widget_get_allocated_height(window));
    cairo_t *cr=cairo_create(surface);
    gtk_widget_draw(window,cr);
    assert(cairo_status(cr)==CAIRO_STATUS_SUCCESS);
    cairo_destroy(cr);
    check_sidebar(surface);
    check_controls(surface,gtk_window_is_maximized(GTK_WINDOW(window))?"Restore":"Maximize");
    cairo_status_t status=getenv("SCREENSHOTS")?cairo_surface_write_to_png(surface,path):CAIRO_STATUS_SUCCESS;
    cairo_surface_destroy(surface);
    assert(status==CAIRO_STATUS_SUCCESS);
}
void refresh(void *data){
    if(transition){
        GdkWindowState flags=gdk_window_get_state(gtk_widget_get_window(window));
        switch(transition){
        case 1:
            if(!(flags&GDK_WINDOW_STATE_ICONIFIED))return;
            gtk_window_deiconify(GTK_WINDOW(window));
            gtk_window_present(GTK_WINDOW(window));
            break;
        case 2:
            if(flags&GDK_WINDOW_STATE_ICONIFIED)return;
            click_control(window_maximize);
            break;
        case 3:
            if(!(flags&GDK_WINDOW_STATE_MAXIMIZED))return;
            capture(is_agent?"agent-max.png":"server-max.png");
            click_control(window_maximize);
            break;
        case 4:
            if(flags&GDK_WINDOW_STATE_MAXIMIZED)return;
            g_signal_connect(window,"destroy",G_CALLBACK(on_destroy),NULL);
            click_control(window_close);
            break;
        default:return;
        }
        transition++;
        return;
    }
    if(is_agent){
        if(step++==0)update_panel("Agent   Stopped","http://localhost:8091","Ready.");
        else {capture("agent.png");transition=1;click_control(window_minimize);}
        return;
    }
    const char *stopped="Server   Stopped    •    Port 8091    •    Route   Off";
    const char *running="Server   Running    •    Port 8091    •    Route   Off";
    const char *local="http://localhost:8091";
    GtkEntry *port=GTK_ENTRY(entries[0][0]);
    switch(step++){
    case 0:
        update_panel(stopped,local,"Start the server to open your dashboard in a browser.");
        break;
    case 1:
        assert(gtk_widget_get_mapped(gateway_start) && !gtk_widget_get_mapped(gateway_stop));
        assert(!gtk_widget_get_mapped(port_row) && !gtk_widget_get_mapped(gateway_open));
        capture("stopped.png");
        gtk_button_clicked(GTK_BUTTON(port_toggle));
        gtk_entry_set_text(port,"9090");
        update_panel(stopped,local,"Editing");
        assert(strcmp(gtk_entry_get_text(port),"9090")==0);
        break;
    case 2:
        assert(gtk_widget_get_mapped(port_row));
        capture("edit.png");
        gtk_button_clicked(GTK_BUTTON(port_toggle));
        assert(strcmp(gtk_entry_get_text(port),"8091")==0);
        gtk_button_clicked(GTK_BUTTON(gateway_start));
        gtk_button_clicked(GTK_BUTTON(gateway_start));
        assert(submitted==1 && busy);
        update_panel(stopped,local,"Working…");
        update_panel(running,local,"Ready. Open the dashboard to see your computers.");
        break;
    case 3:
        assert(!gtk_widget_get_mapped(gateway_start) && gtk_widget_get_mapped(gateway_stop));
        assert(!gtk_widget_get_mapped(port_toggle) && gtk_widget_get_mapped(gateway_open));
        assert(!busy);
        assert(strcmp(gtk_label_get_text(GTK_LABEL(notice_title)),"Latest update")==0);
        capture("running.png");
        update_panel(stopped,local,"Server stopped.");
        gtk_button_clicked(GTK_BUTTON(port_toggle));
        gtk_entry_set_text(port,"9000");
        update_panel("Server   Running    •    Port 8092    •    Route   Off","http://localhost:8092","Ready.");
        assert(strcmp(gtk_entry_get_text(port),"8092")==0 && !gtk_widget_get_visible(port_row));
        break;
    default:
        for(int i=0;i<=page;i++){
            gtk_button_clicked(GTK_BUTTON(nav[i]));
            assert(gtk_notebook_get_current_page(GTK_NOTEBOOK(book))==i);
        }
        transition=1;
        click_control(window_minimize);
    }
}
int main(int argc,char **argv){
    if(g_strcmp0(getenv("DESQLO_PRIVATE_XVFB"),"1"))return 2;
    if(argc==2 && strcmp(argv[1],"agent")==0){
        show_panel(NULL,1,"","","8091","Session");
        return step!=2 || !destroyed || transition!=5;
    }
    show_panel(NULL,0,"","","8091","Gateway");
    return step!=5 || !destroyed || transition!=5;
}
