library(asciiSetupReader)
for (m in c("all","active","none")) { cat("--",m,"\n"); print(as.data.frame(read_ascii_setup("x.dat","s.sas",use_value_labels=FALSE,use_clean_names=FALSE,missing_values=m)))}
cat("-- all, labels\n"); print(as.data.frame(read_ascii_setup("x.dat","s.sas",use_clean_names=FALSE)))
print(asciiSetupReader:::read_setup("s.sas")[c("missing","skipped_missing","recodes")])
