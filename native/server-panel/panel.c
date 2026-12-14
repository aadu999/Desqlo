// GTK 3 adapter for Ubuntu 22.04 and later. The controller owns all processes.
#include <gtk/gtk.h>
extern void perform(void *, int, const char *, const char *);
extern void refresh(void *);
static void *context;
static GtkWidget *window, *box, *state, *url, *detail, *host, *uuid;
static gboolean busy;
static gboolean tick(gpointer unused) { refresh(context); return TRUE; }
void update_panel(const char *s, const char *u, const char *d) {
    gtk_label_set_text(GTK_LABEL(state),s);
    gtk_label_set_text(GTK_LABEL(url),u);
    gtk_label_set_text(GTK_LABEL(detail),d);
    busy = g_str_equal(d,"Working…");
}
static GtkWidget *field(GtkWidget *parent, const char *hint, const char *value, gboolean secret) {
    GtkWidget *e = gtk_entry_new();
    gtk_entry_set_visibility(GTK_ENTRY(e),!secret);
    gtk_entry_set_placeholder_text(GTK_ENTRY(e),hint);
    gtk_entry_set_text(GTK_ENTRY(e),value);
    gtk_box_pack_start(GTK_BOX(parent),e,FALSE,FALSE,0);
    return e;
}
static const char *value(GtkWidget *entry){return gtk_entry_get_text(GTK_ENTRY(entry));}
static void click(GtkButton *sender, gpointer data) {
    if (busy) return;
    int n=GPOINTER_TO_INT(data);
    if(n==7) {
        GtkWidget *dialog=gtk_dialog_new_with_buttons("Reset local admin password",GTK_WINDOW(window),GTK_DIALOG_MODAL,
            "Cancel",GTK_RESPONSE_CANCEL,"Reset password",GTK_RESPONSE_ACCEPT,NULL);
        GtkWidget *content=gtk_dialog_get_content_area(GTK_DIALOG(dialog));
        gtk_container_set_border_width(GTK_CONTAINER(content),16);
        gtk_box_set_spacing(GTK_BOX(content),10);
        gtk_container_add(GTK_CONTAINER(content),gtk_label_new("Stop the server first. All sessions will be signed out.\nDevices and MFA stay paired."));
        GtkWidget *a=field(content,"New password · at least 12 characters","",TRUE);
        GtkWidget *b=field(content,"Confirm password","",TRUE);
        gtk_widget_show_all(dialog);
        if(gtk_dialog_run(GTK_DIALOG(dialog))==GTK_RESPONSE_ACCEPT)
            perform(context,n,value(a),value(b));
        gtk_widget_destroy(dialog);
        return;
    }
    if(n==3||n==5||n==6) {
        GtkWidget *dialog=gtk_message_dialog_new(GTK_WINDOW(window),GTK_DIALOG_MODAL,GTK_MESSAGE_QUESTION,GTK_BUTTONS_OK_CANCEL,
            "%s",n==6?"Close the connector and server? The Quick URL will expire. Named hostnames and enrollment are retained.":
            "Share this gateway over HTTPS? Signed-in viewers can see your devices. Control depends on the agent’s settings. Sessions may reconnect.");
        gtk_dialog_set_default_response(GTK_DIALOG(dialog),GTK_RESPONSE_CANCEL);
        int ok=gtk_dialog_run(GTK_DIALOG(dialog));gtk_widget_destroy(dialog);
        if(ok!=GTK_RESPONSE_OK)return;
    }
    perform(context,n,value(host),value(uuid));
}
static GtkWidget *add(GtkWidget *w) {
    gtk_box_pack_start(GTK_BOX(box),w,FALSE,FALSE,0);
    return w;
}
static GtkWidget *label(const char *markup) {
    GtkWidget *w=add(gtk_label_new(NULL));
    gtk_label_set_markup(GTK_LABEL(w),markup);
    gtk_label_set_xalign(GTK_LABEL(w),0);
    gtk_label_set_line_wrap(GTK_LABEL(w),TRUE);
    gtk_label_set_max_width_chars(GTK_LABEL(w),68);
    return w;
}
static void button(GtkWidget *row,const char *caption,int n){
    GtkWidget *w=gtk_button_new_with_label(caption);
    if(n==1||n==3) gtk_style_context_add_class(gtk_widget_get_style_context(w),"suggested-action");
    gtk_box_pack_start(GTK_BOX(row),w,FALSE,FALSE,0);
    g_signal_connect(w,"clicked",G_CALLBACK(click),GINT_TO_POINTER(n));
}
void show_panel(void *data,const char *h,const char *id){
    context=data;
    if(!gtk_init_check(NULL,NULL))return;
    window=gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(window),"Desqlo Server");
    gtk_window_set_default_size(GTK_WINDOW(window),580,490);
    gtk_container_set_border_width(GTK_CONTAINER(window),24);
    box=gtk_box_new(GTK_ORIENTATION_VERTICAL,12);
    gtk_container_add(GTK_CONTAINER(window),box);
    label("<span size='xx-large' weight='bold'>Desqlo Server</span>");
    state=label("Checking…");
    GtkWidget *row=add(gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8));
    button(row,"Start server",1);button(row,"Stop server",2);button(row,"Open dashboard",8);
    label("<span size='large' weight='bold'>Cloudflare Tunnel</span>");
    label("Use a named tunnel for lasting pairing. Leave both fields empty for a Quick Tunnel. Stop pauses Quick sharing. End test or quitting releases its URL.");
    host=field(box,"Named hostname   •   access.example.org",h,FALSE);
    uuid=field(box,"Cloudflare tunnel UUID",id,FALSE);
    row=add(gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8));
    button(row,"Start tunnel",3);button(row,"Stop tunnel",4);button(row,"Restart tunnel",5);button(row,"End test",6);
    url=label("");gtk_label_set_selectable(GTK_LABEL(url),TRUE);
    detail=label("");
    row=add(gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8));
    button(row,"Reset admin password…",7);button(row,"Advanced setup",9);
    g_signal_connect(window,"destroy",G_CALLBACK(gtk_main_quit),NULL);
    gtk_widget_show_all(window);
    g_timeout_add(250,tick,NULL);
    gtk_main();
}
