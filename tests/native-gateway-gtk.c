// Compile with cc tests/native-gateway-gtk.c $(pkg-config --cflags --libs gtk+-3.0)
// Run with xvfb-run -a ./a.out. Only synthetic callbacks run, never real services.
#include "../native/server-panel/panel.c"
#include <assert.h>

static int submitted, step;
void perform(void *data, int n, const char **args){
    assert(n==1 && strcmp(args[0],"8091")==0);
    submitted++;
}
static void capture(const char *path){
    if (!getenv("SCREENSHOTS")) return;
    cairo_surface_t *surface=cairo_image_surface_create(CAIRO_FORMAT_ARGB32,
        gtk_widget_get_allocated_width(window),gtk_widget_get_allocated_height(window));
    cairo_t *cr=cairo_create(surface);
    gtk_widget_draw(window,cr);
    assert(cairo_status(cr)==CAIRO_STATUS_SUCCESS);
    cairo_destroy(cr);
    cairo_status_t status=cairo_surface_write_to_png(surface,path);
    cairo_surface_destroy(surface);
    assert(status==CAIRO_STATUS_SUCCESS);
}
void refresh(void *data){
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
int main(void){
    show_panel(NULL,0,"","","8091","Gateway");
    return step!=5;
}
