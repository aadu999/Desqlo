#include <gtk/gtk.h>
#include "forms.h"
#include "classic.h"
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
static GtkWidget *rail,*title,*description,*nav[8];
static const char *hints[8],*names[8];
static void style(GtkWidget *w,const char *name){
    gtk_style_context_add_class(gtk_widget_get_style_context(w),name);
}
static void navigate(GtkButton *sender,gpointer data){
    int index=GPOINTER_TO_INT(data);
    for(int i=0;i<=page;i++){
        GtkStyleContext *ctx=gtk_widget_get_style_context(nav[i]);
        if(i==index)gtk_style_context_add_class(ctx,"active");
        else gtk_style_context_remove_class(ctx,"active");
    }
    gtk_notebook_set_current_page(GTK_NOTEBOOK(book),index);
    gtk_label_set_text(GTK_LABEL(title),heading(names[index]));
    gtk_label_set_text(GTK_LABEL(description),hints[index]);
}
static void tab(const char *name,const char *hint){
    page++;
    names[page]=name;hints[page]=hint;
    char *caption=g_strdup_printf("%02d     %s",page+1,name);
    GtkWidget *item=nav[page]=gtk_button_new_with_label(caption);
    g_free(caption);
    gtk_label_set_xalign(GTK_LABEL(gtk_bin_get_child(GTK_BIN(item))),0);
    style(item,"nav");add(rail,item,0);
    g_signal_connect(item,"clicked",G_CALLBACK(navigate),GINT_TO_POINTER(page));
    box=gtk_box_new(GTK_ORIENTATION_VERTICAL,12);
    gtk_notebook_append_page(GTK_NOTEBOOK(book),box,NULL);
}
static void row(void){buttons=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,8);add(box,buttons,0);}
static void section(const char *heading,const char *note){
    GtkWidget *text=label(heading);style(text,"subhead");
    gtk_widget_set_margin_top(text,18);
    add(box,text,0);add(box,label(note),0);
}
static void bindfield(int i,const char *title,GtkWidget *e){
    row();GtkWidget *l=label(title);gtk_widget_set_size_request(l,155,-1);
    style(l,"field-title");add(buttons,l,0);add(buttons,e,1);entries[page][i]=e;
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
    submit(n,tab,args);
    for(int i=0;i<5;i++){
        GtkWidget *e=entries[tab][i];if(e&&GTK_IS_ENTRY(e)&&!gtk_entry_get_visibility(GTK_ENTRY(e)))gtk_entry_set_text(GTK_ENTRY(e),"");
    }
}
static void button(int n,const char *title){
    GtkWidget *b=gtk_button_new_with_label(title);
    if(primary(n))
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
    GtkWidget *d=gtk_dialog_new_with_buttons(verify?"Verify browser":(!strncmp(value,"https://",8)?"Dashboard":"Pair device"),GTK_WINDOW(window),GTK_DIALOG_MODAL,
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
static gboolean draw(GtkWidget *w,cairo_t *c,gpointer role){
    illustrate(c,GPOINTER_TO_INT(role));return FALSE;
}
static GtkWidget *art(int role){
    GtkWidget *area=gtk_drawing_area_new();
    gtk_widget_set_size_request(area,role==BRAND?28:156,role==BRAND?32:106);
    g_signal_connect(area,"draw",G_CALLBACK(draw),GINT_TO_POINTER(role));
    return area;
}
static void theme(void){
    GtkCssProvider *css=gtk_css_provider_new();
    gtk_css_provider_load_from_data(css,
      "#desqlo, #desqlo notebook, #desqlo stack {background:#10151f;color:#eff5ff;border:none;}"
      "#desqlo .rail {background:#0b1019;}"
      "#desqlo label {font:14px 'DejaVu Sans';color:#a2b2c8;}"
      "#desqlo .brand {font-size:23px;font-weight:bold;color:#eff5ff;}"
      "#desqlo .title {font-size:29px;font-weight:bold;color:#eff5ff;}"
      "#desqlo .subhead {font-size:19px;font-weight:bold;color:#eff5ff;}"
      "#desqlo .section {font-size:11px;font-weight:bold;}"
      "#desqlo .mint {color:#72e6c0;}"
      "#desqlo .field-title, #desqlo button label {color:#eff5ff;font-size:13px;font-weight:bold;}"
      "#desqlo entry, #desqlo button {background:#1c2533;color:#eff5ff;border:none;"
      "box-shadow:none;text-shadow:none;border-radius:3px;min-height:40px;padding:0 15px;}"
      "#desqlo entry {caret-color:#72e6c0;}"
      "#desqlo .nav {background:transparent;min-height:47px;}"
      "#desqlo .nav label {color:#a2b2c8;font-size:14px;}"
      "#desqlo button:hover {background:#29384a;}"
      "#desqlo .nav.active {background:#173436;}"
      "#desqlo .nav.active label {color:#72e6c0;}"
      "#desqlo button.suggested-action {background:#72e6c0;}"
      "#desqlo button.suggested-action:hover {background:#92f6d6;}"
      "#desqlo button.suggested-action label {color:#0b1019;}"
      "#desqlo entry:focus,#desqlo button:focus {outline:2px solid #42a6b6;outline-offset:-2px;}"
      "#desqlo textview, #desqlo text {color:#a2b2c8;background:#0b1019;font:14px 'DejaVu Sans';}",-1,NULL);
    gtk_style_context_add_provider_for_screen(gtk_widget_get_screen(window),GTK_STYLE_PROVIDER(css),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    g_object_unref(css);
}
void show_panel(void *data,int agent,const char *h,const char *id,const char *port,const char *initial){
    if(!gtk_init_check(NULL,NULL))return;
    context=data;
    window=gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_widget_set_name(window,"desqlo");theme();
    gtk_window_set_title(GTK_WINDOW(window),agent?"Desqlo Agent":"Desqlo Server");
    gtk_window_set_default_size(GTK_WINDOW(window),990,716);
    GtkWidget *root=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,0);
    gtk_container_add(GTK_CONTAINER(window),root);
    rail=gtk_box_new(GTK_ORIENTATION_VERTICAL,6);style(rail,"rail");
    gtk_widget_set_size_request(rail,205,-1);add(root,rail,0);
    GtkWidget *brand=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,9);
    gtk_widget_set_margin_top(brand,26);gtk_widget_set_margin_start(brand,25);
    add(brand,art(BRAND),0);
    GtkWidget *logo=label("Desqlo");style(logo,"brand");add(brand,logo,0);add(rail,brand,0);
    GtkWidget *config=label("CONFIGURATION");style(config,"section");
    gtk_widget_set_margin_start(config,25);gtk_widget_set_margin_top(config,37);
    gtk_widget_set_margin_bottom(config,10);add(rail,config,0);
    GtkWidget *body=gtk_box_new(GTK_ORIENTATION_VERTICAL,12);
    gtk_widget_set_margin_start(body,40);gtk_widget_set_margin_end(body,40);
    gtk_widget_set_margin_top(body,26);gtk_widget_set_margin_bottom(body,24);
    add(root,body,1);
    GtkWidget *intro=gtk_box_new(GTK_ORIENTATION_HORIZONTAL,16);
    GtkWidget *copy=gtk_box_new(GTK_ORIENTATION_VERTICAL,6);
    GtkWidget *role=label(agent?"AGENT":"SERVER");style(role,"mint");style(role,"section");
    title=label("");style(title,"title");description=label("");
    gtk_label_set_max_width_chars(GTK_LABEL(description),54);
    add(copy,role,0);add(copy,title,0);add(copy,description,0);
    add(intro,copy,1);add(intro,art(agent?MONITOR:SERVER),0);add(body,intro,0);
    state=label("Checking…");style(state,"field-title");add(body,state,0);
    url=label("");style(url,"mint");gtk_label_set_selectable(GTK_LABEL(url),TRUE);
    gtk_label_set_ellipsize(GTK_LABEL(url),PANGO_ELLIPSIZE_MIDDLE);add(body,url,0);
    book=gtk_notebook_new();gtk_notebook_set_show_tabs(GTK_NOTEBOOK(book),FALSE);
    gtk_notebook_set_show_border(GTK_NOTEBOOK(book),FALSE);add(body,book,0);
    layout(agent,h,id,port);
    for(int i=0;i<=page;i++){
        gtk_widget_set_margin_start(nav[i],12);gtk_widget_set_margin_end(nav[i],12);
    }
    GtkWidget *local=label("●   Local controls");style(local,"mint");
    gtk_widget_set_margin_start(local,25);gtk_widget_set_margin_bottom(local,24);
    gtk_box_pack_end(GTK_BOX(rail),local,FALSE,FALSE,0);
    GtkWidget *pane=gtk_scrolled_window_new(NULL,NULL);
    gtk_widget_set_size_request(pane,-1,96);add(body,pane,1);
    output=gtk_text_view_new();gtk_text_view_set_editable(GTK_TEXT_VIEW(output),FALSE);
    gtk_text_view_set_wrap_mode(GTK_TEXT_VIEW(output),GTK_WRAP_WORD_CHAR);
    gtk_text_view_set_left_margin(GTK_TEXT_VIEW(output),16);gtk_text_view_set_top_margin(GTK_TEXT_VIEW(output),14);
    gtk_container_add(GTK_CONTAINER(pane),output);
    g_signal_connect(window,"destroy",G_CALLBACK(gtk_main_quit),NULL);
    gtk_widget_show_all(window);navigate(NULL,GINT_TO_POINTER(startPage(names,initial)));
    g_timeout_add(250,tick,NULL);gtk_main();
}
