#include <gtk/gtk.h>
#include "forms.h"
static GtkWidget *window,*book,*box,*buttons,*state,*url,*output,*entries[8][5];
static void add(GtkWidget *parent,GtkWidget *widget,int stretch){
    gtk_box_pack_start(GTK_BOX(parent),widget,stretch,TRUE,0);
}
static GtkWidget *label(const char *title){
    GtkWidget *w=gtk_label_new(title);
    gtk_label_set_xalign(GTK_LABEL(w),0);
    gtk_label_set_line_wrap(GTK_LABEL(w),TRUE);
    gtk_label_set_max_width_chars(GTK_LABEL(w),78);
    return w;
}
static void tab(const char *name,const char *hint){
    page++;box=gtk_box_new(GTK_ORIENTATION_VERTICAL,10);
    gtk_container_set_border_width(GTK_CONTAINER(box),16);
    gtk_notebook_append_page(GTK_NOTEBOOK(book),box,gtk_label_new(name));
    add(box,label(hint),0);
}
static void row(void){buttons=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8);add(box,buttons,0);}
static void bindfield(int i,const char *title,GtkWidget *e){
    row();GtkWidget *l=label(title);gtk_widget_set_size_request(l,155,-1);
    add(buttons,l,0);add(buttons,e,1);entries[page][i]=e;
    atk_object_set_name(gtk_widget_get_accessible(e),title);
}
static void choose(GtkButton *sender,gpointer data){
    GtkWidget *e=GTK_WIDGET(data);
    int dir=GPOINTER_TO_INT(g_object_get_data(G_OBJECT(e),"dir"));
    GtkWidget *picker=gtk_file_chooser_dialog_new("Select a local path",GTK_WINDOW(window),
        dir?GTK_FILE_CHOOSER_ACTION_SELECT_FOLDER:GTK_FILE_CHOOSER_ACTION_OPEN,
        "Cancel",GTK_RESPONSE_CANCEL,"Select",GTK_RESPONSE_ACCEPT,NULL);
    if(gtk_dialog_run(GTK_DIALOG(picker))==GTK_RESPONSE_ACCEPT){
        char *s=gtk_file_chooser_get_filename(GTK_FILE_CHOOSER(picker));
        if(s){gtk_entry_set_text(GTK_ENTRY(e),s);g_free(s);}
    }
    gtk_widget_destroy(picker);
}
static void field(int i,const char *title,const char *initial,int kind){
    GtkWidget *e=gtk_entry_new();
    gtk_entry_set_visibility(GTK_ENTRY(e),kind!=1);
    gtk_entry_set_text(GTK_ENTRY(e),initial);bindfield(i,title,e);
    if(kind>1){
        g_object_set_data(G_OBJECT(e),"dir",GINT_TO_POINTER(kind==2));
        GtkWidget *b=gtk_button_new_with_label("Browse");
        g_signal_connect(b,"clicked",G_CALLBACK(choose),e);add(buttons,b,0);
    }
}
static void choice(int i,const char *title,const char *options){
    GtkWidget *e=gtk_combo_box_text_new();char **s=g_strsplit(options,"|",-1);
    for(int j=0;s[j];j++)gtk_combo_box_text_append(GTK_COMBO_BOX_TEXT(e),s[j],s[j]);
    gtk_combo_box_set_active(GTK_COMBO_BOX(e),0);g_strfreev(s);bindfield(i,title,e);
}
static void clicked(GtkButton *sender,gpointer data){
    if(busy)return;
    int n=GPOINTER_TO_INT(data),tab=gtk_notebook_get_current_page(GTK_NOTEBOOK(book));
    const char *prompt=confirmation(n);
    if(prompt){
        GtkWidget *d=gtk_message_dialog_new(GTK_WINDOW(window),GTK_DIALOG_MODAL,GTK_MESSAGE_QUESTION,GTK_BUTTONS_OK_CANCEL,"%s",prompt);
        gtk_dialog_set_default_response(GTK_DIALOG(d),GTK_RESPONSE_CANCEL);
        int ok=gtk_dialog_run(GTK_DIALOG(d));gtk_widget_destroy(d);if(ok!=GTK_RESPONSE_OK)return;
    }
    const char *args[5];
    for(int i=0;i<5;i++){
        GtkWidget *e=entries[tab][i];
        args[i]=!e?"":GTK_IS_ENTRY(e)?gtk_entry_get_text(GTK_ENTRY(e)):gtk_combo_box_get_active_id(GTK_COMBO_BOX(e));
    }
    perform(context,n,args);
    for(int i=0;i<5;i++){
        GtkWidget *e=entries[tab][i];if(e&&GTK_IS_ENTRY(e)&&!gtk_entry_get_visibility(GTK_ENTRY(e)))gtk_entry_set_text(GTK_ENTRY(e),"");
    }
}
static void button(int n,const char *title){
    GtkWidget *b=gtk_button_new_with_label(title);
    if(n==1||n==3||n==10||n==20||n==22||n==25||n==30||n==40)
        gtk_style_context_add_class(gtk_widget_get_style_context(b),"suggested-action");
    add(buttons,b,0);g_signal_connect(b,"clicked",G_CALLBACK(clicked),GINT_TO_POINTER(n));
}
void update_panel(const char *s,const char *u,const char *d){
    gtk_label_set_text(GTK_LABEL(state),s);gtk_label_set_text(GTK_LABEL(url),u);
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(output)),d,-1);
    busy=g_str_equal(d,"Working…");
}
static gboolean expire(gpointer d){gtk_dialog_response(GTK_DIALOG(d),GTK_RESPONSE_CANCEL);return G_SOURCE_REMOVE;}
void show_qr(const char *value,const char *description,const unsigned char *data,int size,int verify){
    GtkWidget *d=gtk_dialog_new_with_buttons(verify?"Verify browser":"Pair device",GTK_WINDOW(window),GTK_DIALOG_MODAL,
        verify?"Cancel":"Done",GTK_RESPONSE_CANCEL,NULL);
    GtkWidget *c=gtk_dialog_get_content_area(GTK_DIALOG(d));
    gtk_container_set_border_width(GTK_CONTAINER(c),18);gtk_box_set_spacing(GTK_BOX(c),10);
    add(c,label(description),0);
    int scale=280/size,w=size*scale;
    GdkPixbuf *buf=gdk_pixbuf_new(GDK_COLORSPACE_RGB,FALSE,8,w,w);
    for(int y=0;y<w;y++)for(int x=0;x<w;x++)
        memset(gdk_pixbuf_get_pixels(buf)+y*gdk_pixbuf_get_rowstride(buf)+x*3,data[y/scale*size+x/scale],3);
    add(c,gtk_image_new_from_pixbuf(buf),0);g_object_unref(buf);
    GtkWidget *v=label(value);gtk_label_set_selectable(GTK_LABEL(v),TRUE);
    gtk_label_set_line_wrap_mode(GTK_LABEL(v),PANGO_WRAP_CHAR);add(c,v,0);
    GtkWidget *code=gtk_entry_new();
    if(verify){
        gtk_entry_set_visibility(GTK_ENTRY(code),FALSE);
        gtk_entry_set_placeholder_text(GTK_ENTRY(code),"Six-digit authenticator code");
        gtk_entry_set_max_length(GTK_ENTRY(code),6);add(c,code,0);
        gtk_dialog_add_button(GTK_DIALOG(d),"Verify and pair",GTK_RESPONSE_ACCEPT);
    }else gtk_widget_destroy(code);
    gtk_widget_show_all(d);
    guint timer=g_timeout_add_seconds(verify?180:300,expire,d);
    int result=gtk_dialog_run(GTK_DIALOG(d));
    if(g_main_context_find_source_by_id(NULL,timer))g_source_remove(timer);
    const char *args[5]={verify?gtk_entry_get_text(GTK_ENTRY(code)):"","","","",""};
    perform(context,verify && result==GTK_RESPONSE_ACCEPT?26:28,args);
    gtk_widget_destroy(d);
}
static gboolean tick(gpointer ptr){refresh(context);return TRUE;}
void show_panel(void *data,int agent,const char *h,const char *id,const char *port){
    if(!gtk_init_check(NULL,NULL))return;
    context=data;
    window=gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(window),agent?"Desqlo Agent":"Desqlo Server");
    gtk_window_set_default_size(GTK_WINDOW(window),740,agent?705:610);
    gtk_container_set_border_width(GTK_CONTAINER(window),20);
    GtkWidget *root=gtk_box_new(GTK_ORIENTATION_VERTICAL,10);
    gtk_container_add(GTK_CONTAINER(window),root);
    GtkWidget *title=label("");
    gtk_label_set_markup(GTK_LABEL(title),agent?"<span size='xx-large' weight='bold'>Desqlo Agent</span>":"<span size='xx-large' weight='bold'>Desqlo Server</span>");
    add(root,title,0);state=label("Checking…");add(root,state,0);
    url=label("");gtk_label_set_selectable(GTK_LABEL(url),TRUE);add(root,url,0);
    book=gtk_notebook_new();add(root,book,0);
    layout(agent,h,id,port);
    GtkWidget *pane=gtk_scrolled_window_new(NULL,NULL);
    gtk_widget_set_size_request(pane,-1,118);add(root,pane,1);
    output=gtk_text_view_new();gtk_text_view_set_editable(GTK_TEXT_VIEW(output),FALSE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(output),GTK_WRAP_WORD_CHAR);
    gtk_text_view_set_left_margin(GTK_TEXT_VIEW(output),10);gtk_text_view_set_top_margin(GTK_TEXT_VIEW(output),8);
    gtk_container_add(GTK_CONTAINER(pane),output);
    g_signal_connect(window,"destroy",G_CALLBACK(gtk_main_quit),NULL);
    gtk_widget_show_all(window);g_timeout_add(250,tick,NULL);gtk_main();
}
