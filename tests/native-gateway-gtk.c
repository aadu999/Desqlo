// In native/server-panel run rustc --edition=2021 build.rs -o /tmp/icon-build and
// CARGO_CFG_TARGET_OS=linux CARGO_CFG_TARGET_ARCH=x86_64 OUT_DIR=/tmp /tmp/icon-build
// From repository root compile with cc -include /tmp/icons.h tests/native-gateway-gtk.c $(pkg-config --cflags --libs gtk+-3.0 x11)
// Run with xvfb-run -a ./a.out and xvfb-run -a ./a.out agent. Only synthetic callbacks run, never real services.
#include "../native/server-panel/panel.c"
#include <assert.h>
#include <gdk/gdkx.h>
#include <X11/Xutil.h>
#include <X11/Xatom.h>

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

static int submitted, step;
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
    cairo_status_t status=getenv("SCREENSHOTS")?cairo_surface_write_to_png(surface,path):CAIRO_STATUS_SUCCESS;
    cairo_surface_destroy(surface);
    assert(status==CAIRO_STATUS_SUCCESS);
}
void refresh(void *data){
    if(is_agent){
        if(step++==0)update_panel("Agent   Stopped","http://localhost:8091","Ready.");
        else {capture("agent.png");gtk_main_quit();}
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
        gtk_main_quit();
    }
}
int main(int argc,char **argv){
    if(argc==2 && strcmp(argv[1],"agent")==0){
        show_panel(NULL,1,"","","8091","Session");
        return step!=2;
    }
    show_panel(NULL,0,"","","8091","Gateway");
    return step!=5;
}
